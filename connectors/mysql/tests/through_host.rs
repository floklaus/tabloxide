//! Runs the connector program through the connector host against MySQL in a Docker
//! container. These tests need Docker, as the PostgreSQL tests do:
//! `cargo test -p tabloxide-connector-mysql -- --ignored`

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tabloxide_connector_host::{ConnectorProcess, EngineRegistry, MANIFEST_FILE, RemoteAdapter};
use tabloxide_core::{
    CellChange, ColumnKind, ConnectErrorKind, ConnectionProfile, ConstraintKind, DbAdapter,
    EditCheck, EditOutcome, Engine, Outcome, QueryErrorKind, QueryLanguage, QuerySession,
    RelationKind, RowChange, RunLimits, RunTarget, Secret, TlsMode,
};
use testcontainers_modules::testcontainers::core::{IntoContainerPort, WaitFor};
use testcontainers_modules::testcontainers::runners::AsyncRunner;
use testcontainers_modules::testcontainers::{ContainerAsync, GenericImage, ImageExt};

const IMAGE: &str = "mysql";
const TAG: &str = "8.4";
const PORT: u16 = 3306;
const PASSWORD: &str = "tabloxide";
/// The second start of the server, after the setup of the data folder.
const READY: &str = "port: 3306  MySQL Community Server";
const LIMITS: RunLimits = RunLimits {
    page_rows: 500,
    buffered_rows: 1000,
};

type Server = ContainerAsync<GenericImage>;

async fn start_server() -> (Server, ConnectionProfile) {
    let container = GenericImage::new(IMAGE, TAG)
        .with_exposed_port(PORT.tcp())
        .with_wait_for(WaitFor::message_on_either_std(READY))
        .with_env_var("MYSQL_ROOT_PASSWORD", PASSWORD)
        .with_env_var("MYSQL_DATABASE", "shop")
        .start()
        .await
        .expect("the MySQL container must start");
    let mut profile = ConnectionProfile::template();
    profile.engine = Engine::new("mysql");
    profile.host = container.get_host().await.unwrap().to_string();
    profile.port = container.get_host_port_ipv4(PORT).await.unwrap();
    profile.database = "shop".to_owned();
    profile.user = "root".to_owned();
    profile.tls_mode = TlsMode::Disable;
    profile.connect_timeout_secs = 10;
    (container, profile)
}

fn password() -> Secret {
    Secret::new(PASSWORD.to_owned())
}

async fn start_connector() -> RemoteAdapter {
    let program = Path::new(env!("CARGO_BIN_EXE_tabloxide-connector-mysql"));
    let process = ConnectorProcess::start(program, &[], &[], "mysql")
        .await
        .expect("the connector must start");
    RemoteAdapter::new(Arc::new(process))
}

async fn open(adapter: &RemoteAdapter, profile: &ConnectionProfile) -> QuerySession {
    let session = adapter
        .connect(profile, Some(&password()), Path::new("/"))
        .await
        .expect("the session must open");
    QuerySession::new(session, QueryLanguage::SqlMysql)
}

fn rows(outcome: &Outcome) -> (Vec<String>, Vec<Vec<Option<String>>>) {
    match outcome {
        Outcome::Rows { columns, rows, .. } => (
            columns.iter().map(|column| column.name.clone()).collect(),
            rows.clone(),
        ),
        other => panic!("not rows: {other:?}"),
    }
}

fn text(value: &str) -> Option<String> {
    Some(value.to_owned())
}

/// Runs a script and panics if a statement fails.
async fn run_ok(session: &QuerySession, script: &str) {
    let report = session.run(script, RunTarget::All, LIMITS).await;
    for statement in &report.statements {
        if let Outcome::Failed { error, .. } = &statement.outcome {
            panic!("{:?}: {error:?}", statement.range);
        }
    }
}

/// The manifest does not tell if a connector gives execution plans. Thus the engine
/// list has this data only after the connector started. This test needs no Docker.
#[tokio::test(flavor = "multi_thread")]
async fn the_engine_list_has_the_data_of_the_connector() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("dev").join("mysql");
    std::fs::create_dir_all(&folder).unwrap();
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join(MANIFEST_FILE);
    std::fs::copy(manifest, folder.join(MANIFEST_FILE)).unwrap();
    let program = Path::new(env!("CARGO_BIN_EXE_tabloxide-connector-mysql"));
    std::fs::copy(program, folder.join(program.file_name().unwrap())).unwrap();
    let registry = EngineRegistry::new(
        Vec::new(),
        root.path().join("installed"),
        Some(root.path().join("dev")),
    );
    let entry = |registry: &EngineRegistry| {
        registry
            .list()
            .into_iter()
            .find(|entry| entry.info.engine.as_str() == "mysql")
            .expect("the list must have the connector")
    };

    let before = entry(&registry);
    registry
        .adapter(&Engine::new("mysql"))
        .await
        .expect("the connector must start");
    let after = entry(&registry);

    assert_eq!(before.info.display_name, "MySQL");
    assert_eq!(before.info.language, QueryLanguage::SqlMysql);
    assert_eq!(before.info.default_port, Some(PORT));
    assert!(after.info.capabilities.explain_plan);
    assert!(after.info.capabilities.row_edit);
    assert!(after.info.capabilities.cancel);
}

/// A connection without a server fails with advice. This test needs no Docker.
#[tokio::test(flavor = "multi_thread")]
async fn a_port_without_a_server_is_not_reachable() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let mut profile = ConnectionProfile::template();
    profile.engine = Engine::new("mysql");
    profile.host = "127.0.0.1".to_owned();
    profile.port = port;
    profile.user = "root".to_owned();
    profile.tls_mode = TlsMode::Disable;
    profile.connect_timeout_secs = 2;
    let adapter = start_connector().await;

    let error = adapter
        .test_connection(&profile, None, Path::new("/"))
        .await
        .unwrap_err();

    assert_eq!(error.kind, ConnectErrorKind::Unreachable);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn statements_results_plans_and_the_catalog_through_the_connector() {
    let (_container, profile) = start_server().await;
    let adapter = start_connector().await;
    let info = adapter
        .test_connection(&profile, Some(&password()), Path::new("/"))
        .await
        .unwrap();
    assert!(info.version.starts_with("MySQL 8.4"), "{}", info.version);
    let session = open(&adapter, &profile).await;
    run_ok(
        &session,
        "CREATE TABLE owner (name VARCHAR(20) PRIMARY KEY);
         CREATE TABLE item (
           id INT UNSIGNED AUTO_INCREMENT PRIMARY KEY,
           price DECIMAL(10,2) NOT NULL DEFAULT 0,
           `the name` VARCHAR(20),
           data VARBINARY(4),
           flags BIT(3),
           seen DATETIME(3),
           doc JSON,
           ok TINYINT(1),
           owner VARCHAR(20),
           CONSTRAINT positive CHECK (price >= 0),
           CONSTRAINT fk_owner FOREIGN KEY (owner) REFERENCES owner (name) ON DELETE CASCADE,
           INDEX by_name (`the name`)
         );
         INSERT INTO owner VALUES ('ann');
         INSERT INTO item (price, `the name`, data, flags, seen, doc, ok, owner)
           VALUES (1.5, 'héllo', 0xDEADBEEF, b'101', '2024-01-02 03:04:05.123', '{\"a\": 1}', 1, 'ann');
         CREATE VIEW cheap AS SELECT id FROM item WHERE price < 10;",
    )
    .await;

    let report = session
        .run(
            "SELECT id, price, `the name`, data, flags, seen, doc, ok FROM item",
            RunTarget::All,
            LIMITS,
        )
        .await;
    let outcome = &report.statements[0].outcome;
    let (names, values) = rows(outcome);
    assert_eq!(names[2], "the name");
    assert_eq!(
        values,
        [[
            text("1"),
            text("1.50"),
            text("héllo"),
            text("0xDEADBEEF"),
            text("b'101'"),
            text("2024-01-02 03:04:05.123"),
            text("{\"a\": 1}"),
            text("1"),
        ]]
    );
    if let Outcome::Rows { columns, .. } = outcome {
        assert_eq!(columns[0].type_name.as_deref(), Some("int unsigned"));
        assert_eq!(columns[1].kind, ColumnKind::Number);
        assert_eq!(columns[5].kind, ColumnKind::Temporal);
        assert_eq!(columns[6].kind, ColumnKind::Json);
        assert_eq!(columns[7].kind, ColumnKind::Boolean);
    }

    // A syntax error has its position.
    let report = session
        .run("SELECT 1\nFORM item", RunTarget::All, LIMITS)
        .await;
    match &report.statements[0].outcome {
        Outcome::Failed { error, .. } => {
            assert_eq!(error.kind, QueryErrorKind::Database);
            // The server reads `FORM` as an alias. Thus the error is at `item`.
            assert_eq!(error.position, Some(15));
            assert_eq!(error.code.as_deref(), Some("42000"));
        }
        other => panic!("{other:?}"),
    }

    // A warning is a message of the statement.
    let report = session
        .run(
            "INSERT INTO owner VALUES ('a name that is much too long')",
            RunTarget::All,
            LIMITS,
        )
        .await;
    match &report.statements[0].outcome {
        Outcome::Failed { error, .. } => assert!(error.message.contains("too long"), "{error:?}"),
        other => panic!("{other:?}"),
    }
    let report = session
        .run(
            "SELECT CAST('12abc' AS SIGNED) AS n",
            RunTarget::All,
            LIMITS,
        )
        .await;
    let messages = &report.statements[0].messages;
    assert!(
        messages.iter().any(|message| message.contains("1292")),
        "{messages:?}"
    );

    // A routine with a body, with DELIMITER lines, and a call with two results.
    run_ok(
        &session,
        "DELIMITER //
         CREATE PROCEDURE two_results(IN n INT)
         BEGIN
           IF n > 0 THEN SELECT n AS first; ELSE SELECT 0 AS first; END IF;
           SELECT 2 AS second;
         END//
         DELIMITER ;",
    )
    .await;
    let report = session
        .run("CALL two_results(5)", RunTarget::All, LIMITS)
        .await;
    assert_eq!(rows(&report.statements[0].outcome).1, [[text("5")]]);
    let messages = &report.statements[0].messages;
    assert!(
        messages
            .iter()
            .any(|message| message.contains("more than one result")),
        "{messages:?}"
    );

    // The catalog.
    let mut raw = adapter
        .connect(&profile, Some(&password()), Path::new("/"))
        .await
        .unwrap();
    let schemas = raw.schemas().await.unwrap();
    assert_eq!(schemas[0].name, "shop");
    assert!(
        schemas
            .iter()
            .any(|schema| schema.name == "mysql" && schema.is_system)
    );
    let relations = raw.relations("shop").await.unwrap();
    let kinds: Vec<(&str, RelationKind)> = relations
        .iter()
        .map(|relation| (relation.name.as_str(), relation.kind))
        .collect();
    assert_eq!(
        kinds,
        [
            ("cheap", RelationKind::View),
            ("item", RelationKind::Table),
            ("owner", RelationKind::Table)
        ]
    );
    let detail = raw.relation_detail("shop", "item").await.unwrap();
    assert_eq!(detail.columns[0].data_type, "int unsigned auto_increment");
    assert!(detail.columns[0].is_primary_key);
    assert_eq!(detail.columns[1].default.as_deref(), Some("0.00"));
    assert!(detail.indexes.iter().any(|index| index.is_primary));
    assert!(
        detail
            .indexes
            .iter()
            .any(|index| index.definition.contains("`by_name`"))
    );
    let kinds: Vec<ConstraintKind> = detail.constraints.iter().map(|c| c.kind).collect();
    assert!(kinds.contains(&ConstraintKind::PrimaryKey));
    assert!(kinds.contains(&ConstraintKind::ForeignKey));
    assert!(kinds.contains(&ConstraintKind::Check));
    assert!(raw.relation_detail("shop", "nothing").await.is_err());
    assert_eq!(
        raw.sample_statement("shop", "item", 5).await,
        "SELECT * FROM `shop`.`item` LIMIT 5"
    );

    // The plans.
    let estimate = raw
        .read_plan("SELECT * FROM item WHERE `the name` = 'x'", false)
        .await
        .unwrap();
    assert!(estimate.statement.starts_with("EXPLAIN FORMAT=TREE"));
    let plan = estimate.plan.expect("a plan in the common form");
    assert!(!plan.is_measured);
    let measured = raw
        .read_plan(
            "SELECT count(*) FROM item i JOIN owner o ON o.name = i.owner",
            true,
        )
        .await
        .unwrap();
    let plan = measured.plan.expect("a plan in the common form");
    assert!(plan.is_measured);
    assert!(plan.total_ms.is_some());
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn pages_a_cancel_and_the_query_timeout() {
    let (_container, mut profile) = start_server().await;
    let adapter = start_connector().await;
    let session = Arc::new(open(&adapter, &profile).await);
    run_ok(
        &session,
        "SET SESSION cte_max_recursion_depth = 10000;
         CREATE TABLE numbers (n INT PRIMARY KEY);
         INSERT INTO numbers
           WITH RECURSIVE seq (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM seq WHERE n < 5000)
           SELECT n FROM seq;",
    )
    .await;

    // A large result stays open and comes in pages.
    let report = session
        .run("SELECT n FROM numbers ORDER BY n", RunTarget::All, LIMITS)
        .await;
    let result = report.open_result.expect("the result stays open");
    assert_eq!(rows(&report.statements[0].outcome).1.len(), 500);
    let next = session.fetch(result, 500).await.unwrap();
    assert_eq!(next.rows[0][0].as_deref(), Some("501"));
    assert!(!next.is_complete);
    // The next statement closes the open result, which stops it on the server.
    let report = session.run("SELECT 'next'", RunTarget::All, LIMITS).await;
    assert_eq!(rows(&report.statements[0].outcome).1, [[text("next")]]);
    let report = session
        .run("SELECT n FROM numbers ORDER BY n", RunTarget::All, LIMITS)
        .await;
    let result = report.open_result.expect("the result stays open");
    let mut fetched = 500;
    let last = loop {
        let page = session.fetch(result, 2000).await.unwrap();
        assert!(page.error.is_none(), "{:?}", page.error);
        fetched += page.rows.len();
        if page.is_complete {
            break page;
        }
    };
    assert_eq!(fetched, 5000);
    assert_eq!(last.total_rows, Some(5000));

    // A cancel stops a slow statement, and the session runs the next one.
    let slow = "SELECT count(*) FROM numbers a, numbers b, numbers c WHERE a.n + b.n + c.n < 0";
    let runner = Arc::clone(&session);
    let run = tokio::spawn(async move { runner.run(slow, RunTarget::All, LIMITS).await });
    tokio::time::sleep(Duration::from_millis(800)).await;
    let started = Instant::now();
    session.cancel().await.unwrap();
    let report = run.await.unwrap();
    match &report.statements[0].outcome {
        Outcome::Failed { error, .. } => assert_eq!(error.kind, QueryErrorKind::Cancelled),
        other => panic!("{other:?}"),
    }
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "the cancel is fast"
    );
    let report = session.run("SELECT 1", RunTarget::All, LIMITS).await;
    assert_eq!(rows(&report.statements[0].outcome).1, [[text("1")]]);

    profile.query_timeout_secs = Some(1);
    let session = open(&adapter, &profile).await;
    let report = session.run(slow, RunTarget::All, LIMITS).await;
    match &report.statements[0].outcome {
        Outcome::Failed { error, .. } => assert_eq!(error.kind, QueryErrorKind::Timeout),
        other => panic!("{other:?}"),
    }
    let report = session.run("SELECT 2", RunTarget::All, LIMITS).await;
    assert_eq!(rows(&report.statements[0].outcome).1, [[text("2")]]);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn read_only_the_password_the_database_and_tls() {
    let (_container, profile) = start_server().await;
    let adapter = start_connector().await;
    let writer = open(&adapter, &profile).await;
    run_ok(&writer, "CREATE TABLE t (a INT PRIMARY KEY)").await;

    let mut read_only = profile.clone();
    read_only.read_only = true;
    let session = open(&adapter, &read_only).await;
    for statement in [
        "INSERT INTO t VALUES (1)",
        "SET SESSION transaction_read_only = OFF",
    ] {
        let report = session.run(statement, RunTarget::All, LIMITS).await;
        match &report.statements[0].outcome {
            Outcome::Failed { error, .. } => assert!(error.message.contains("read-only")),
            other => panic!("{statement}: {other:?}"),
        }
    }
    // The server also refuses a change in a statement that starts with a read word.
    let report = session
        .run(
            "WITH a AS (SELECT 1) UPDATE t SET a = 2",
            RunTarget::All,
            LIMITS,
        )
        .await;
    assert!(matches!(
        &report.statements[0].outcome,
        Outcome::Failed { .. }
    ));

    let wrong = Secret::new("wrong".to_owned());
    let error = adapter
        .test_connection(&profile, Some(&wrong), Path::new("/"))
        .await
        .unwrap_err();
    assert_eq!(error.kind, ConnectErrorKind::Authentication);
    let mut missing = profile.clone();
    missing.database = "nothing".to_owned();
    let error = adapter
        .test_connection(&missing, Some(&password()), Path::new("/"))
        .await
        .unwrap_err();
    assert_eq!(error.kind, ConnectErrorKind::DatabaseNotFound);

    // MySQL makes its own certificate. `require` encrypts without a check of it, and
    // `verify-full` refuses it.
    let mut tls = profile.clone();
    tls.tls_mode = TlsMode::Require;
    let session = open(&adapter, &tls).await;
    let report = session
        .run(
            "SHOW SESSION STATUS LIKE 'Ssl_cipher'",
            RunTarget::All,
            LIMITS,
        )
        .await;
    let cipher = rows(&report.statements[0].outcome).1[0][1]
        .clone()
        .unwrap_or_default();
    assert!(!cipher.is_empty(), "the connection must use TLS");
    tls.tls_mode = TlsMode::VerifyFull;
    let error = adapter
        .test_connection(&tls, Some(&password()), Path::new("/"))
        .await
        .unwrap_err();
    assert_eq!(error.kind, ConnectErrorKind::Tls);
}

fn set(column: u32, value: Option<&str>) -> CellChange {
    CellChange {
        column,
        value: value.map(str::to_owned),
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn rows_change_in_the_grid_in_one_transaction() {
    let (_container, profile) = start_server().await;
    let adapter = start_connector().await;
    let session = open(&adapter, &profile).await;
    run_ok(
        &session,
        "CREATE TABLE item (
           id INT UNSIGNED AUTO_INCREMENT PRIMARY KEY,
           name VARCHAR(10) NOT NULL,
           data VARBINARY(4),
           seen DATETIME(3)
         );
         INSERT INTO item (name, data) VALUES ('a', 0x01), ('b', NULL);
         CREATE TABLE plain (id INT PRIMARY KEY, v INT) ENGINE = MyISAM;
         INSERT INTO plain VALUES (1, 1);",
    )
    .await;
    let mut raw = adapter
        .connect(&profile, Some(&password()), Path::new("/"))
        .await
        .unwrap();
    let names: Vec<String> = ["id", "name", "data", "seen"]
        .iter()
        .map(|name| (*name).to_owned())
        .collect();
    let target = match raw
        .check_edit("SELECT id, name, data, seen FROM item", &names)
        .await
    {
        EditCheck::Editable { target } => target,
        EditCheck::ReadOnly { reason } => panic!("{reason}"),
    };
    assert_eq!(target.schema, "shop");
    assert!(target.is_atomic);

    let changes = vec![
        RowChange::Update {
            key: vec!["1".to_owned()],
            cells: vec![
                set(1, Some("it's")),
                set(2, Some("0xBEEF")),
                set(3, Some("2024-05-06 07:08:09.5")),
            ],
        },
        RowChange::Insert {
            cells: vec![set(1, Some("new"))],
        },
        RowChange::Delete {
            key: vec!["2".to_owned()],
        },
    ];
    let shown = raw.edit_statements(&target, &changes).await.unwrap();
    assert_eq!(
        shown[0],
        "UPDATE `shop`.`item` SET `name` = 'it''s', `data` = 0xBEEF, `seen` = '2024-05-06 07:08:09.5' WHERE `id` = '1';"
    );
    let outcome = raw.apply_edits(&target, &changes).await;
    let EditOutcome::Committed { rows: changed } = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(
        changed[0],
        Some(vec![
            text("1"),
            text("it's"),
            text("0xBEEF"),
            text("2024-05-06 07:08:09.500")
        ])
    );
    assert_eq!(changed[1], Some(vec![text("3"), text("new"), None, None]));
    assert_eq!(changed[2], None);

    // A failure undoes each change of the commit.
    let failing = vec![
        RowChange::Update {
            key: vec!["1".to_owned()],
            cells: vec![set(1, Some("undone"))],
        },
        RowChange::Update {
            key: vec!["3".to_owned()],
            cells: vec![set(1, Some("a value that is too long"))],
        },
    ];
    match raw.apply_edits(&target, &failing).await {
        EditOutcome::Failed {
            change, committed, ..
        } => {
            assert_eq!(change, Some(1));
            assert!(committed.is_empty());
        }
        other => panic!("{other:?}"),
    }
    let report = session
        .run("SELECT name FROM item WHERE id = 1", RunTarget::All, LIMITS)
        .await;
    assert_eq!(rows(&report.statements[0].outcome).1, [[text("it's")]]);

    // A row that another session deleted is a failure of its change.
    let gone = vec![RowChange::Delete {
        key: vec!["99".to_owned()],
    }];
    match raw.apply_edits(&target, &gone).await {
        EditOutcome::Failed { change, error, .. } => {
            assert_eq!(change, Some(0));
            assert!(error.message.contains("not in the table"));
        }
        other => panic!("{other:?}"),
    }

    // MyISAM has no transactions: the changes before a failure stay.
    let plain_names = vec!["id".to_owned(), "v".to_owned()];
    let plain = match raw
        .check_edit("SELECT id, v FROM plain", &plain_names)
        .await
    {
        EditCheck::Editable { target } => target,
        EditCheck::ReadOnly { reason } => panic!("{reason}"),
    };
    assert!(!plain.is_atomic);
    let partial = vec![
        RowChange::Update {
            key: vec!["1".to_owned()],
            cells: vec![set(1, Some("5"))],
        },
        RowChange::Update {
            key: vec!["1".to_owned()],
            cells: vec![set(1, Some("not a number"))],
        },
    ];
    match raw.apply_edits(&plain, &partial).await {
        EditOutcome::Failed {
            change, committed, ..
        } => {
            assert_eq!(change, Some(1));
            assert_eq!(committed, [Some(vec![text("1"), text("5")])]);
        }
        other => panic!("{other:?}"),
    }

    // A view and a join cannot change.
    let check = raw
        .check_edit(
            "SELECT a.id FROM item a JOIN plain b ON a.id = b.id",
            &["id".to_owned()],
        )
        .await;
    assert!(matches!(check, EditCheck::ReadOnly { .. }));
}

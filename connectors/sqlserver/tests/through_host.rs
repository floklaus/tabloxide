//! Runs the connector program through the connector host against SQL Server in a
//! Docker container. These tests need Docker, as the PostgreSQL tests do:
//! `cargo test -p tabloxide-connector-sqlserver -- --ignored`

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

const IMAGE: &str = "mcr.microsoft.com/mssql/server";
const TAG: &str = "2022-latest";
const PORT: u16 = 1433;
const PASSWORD: &str = "Tabloxide1!";
const READY: &str = "SQL Server is now ready for client connections";
const LIMITS: RunLimits = RunLimits {
    page_rows: 500,
    buffered_rows: 1000,
};

type Server = ContainerAsync<GenericImage>;

/// Starts a server and makes the database `shop`.
async fn start_server() -> (Server, ConnectionProfile) {
    let container = GenericImage::new(IMAGE, TAG)
        .with_exposed_port(PORT.tcp())
        .with_wait_for(WaitFor::message_on_either_std(READY))
        .with_env_var("ACCEPT_EULA", "Y")
        .with_env_var("MSSQL_SA_PASSWORD", PASSWORD)
        .start()
        .await
        .expect("the SQL Server container must start");
    let mut profile = ConnectionProfile::template();
    profile.engine = Engine::new("sqlserver");
    profile.host = container.get_host().await.unwrap().to_string();
    profile.port = container.get_host_port_ipv4(PORT).await.unwrap();
    profile.user = "sa".to_owned();
    profile.tls_mode = TlsMode::Require;
    profile.connect_timeout_secs = 20;
    let adapter = start_connector().await;
    // The server accepts logins a moment after the message.
    let mut session = None;
    for _ in 0..30 {
        if let Ok(opened) = adapter
            .connect(&profile, Some(&password()), Path::new("/"))
            .await
        {
            session = Some(QuerySession::new(opened, QueryLanguage::SqlTsql));
            break;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    let session = session.expect("the server must accept the login");
    run_ok(&session, "CREATE DATABASE shop").await;
    profile.database = "shop".to_owned();
    (container, profile)
}

fn password() -> Secret {
    Secret::new(PASSWORD.to_owned())
}

async fn start_connector() -> RemoteAdapter {
    let program = Path::new(env!("CARGO_BIN_EXE_tabloxide-connector-sqlserver"));
    let process = ConnectorProcess::start(program, &[], &[], "sqlserver")
        .await
        .expect("the connector must start");
    RemoteAdapter::new(Arc::new(process))
}

async fn open(adapter: &RemoteAdapter, profile: &ConnectionProfile) -> QuerySession {
    let session = adapter
        .connect(profile, Some(&password()), Path::new("/"))
        .await
        .expect("the session must open");
    QuerySession::new(session, QueryLanguage::SqlTsql)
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
    let folder = root.path().join("dev").join("sqlserver");
    std::fs::create_dir_all(&folder).unwrap();
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join(MANIFEST_FILE);
    std::fs::copy(manifest, folder.join(MANIFEST_FILE)).unwrap();
    let program = Path::new(env!("CARGO_BIN_EXE_tabloxide-connector-sqlserver"));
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
            .find(|entry| entry.info.engine.as_str() == "sqlserver")
            .expect("the list must have the connector")
    };

    let before = entry(&registry);
    registry
        .adapter(&Engine::new("sqlserver"))
        .await
        .expect("the connector must start");
    let after = entry(&registry);

    assert_eq!(before.info.display_name, "SQL Server");
    assert_eq!(before.info.language, QueryLanguage::SqlTsql);
    assert_eq!(before.info.default_port, Some(PORT));
    assert!(after.info.capabilities.explain_plan);
    assert!(after.info.capabilities.row_edit);
}

/// A connection without a server fails with advice. This test needs no Docker.
#[tokio::test(flavor = "multi_thread")]
async fn a_port_without_a_server_is_not_reachable() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let mut profile = ConnectionProfile::template();
    profile.engine = Engine::new("sqlserver");
    profile.host = "127.0.0.1".to_owned();
    profile.port = port;
    profile.user = "sa".to_owned();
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
    assert!(
        info.version.starts_with("SQL Server 2022 16."),
        "{}",
        info.version
    );
    let session = open(&adapter, &profile).await;
    run_ok(
        &session,
        "CREATE TABLE owner (name nvarchar(20) PRIMARY KEY);
         CREATE TABLE item (
           id int IDENTITY PRIMARY KEY,
           price decimal(10,2) NOT NULL DEFAULT 0,
           [the name] nvarchar(20),
           data varbinary(4),
           seen datetime2(3),
           ok bit,
           owner nvarchar(20) CONSTRAINT fk_owner REFERENCES owner (name) ON DELETE CASCADE,
           CONSTRAINT positive CHECK (price >= 0)
         );
         CREATE INDEX by_name ON item ([the name]) INCLUDE (price);
         INSERT INTO owner VALUES (N'ann');
         INSERT INTO item (price, [the name], data, seen, ok, owner)
           VALUES (1.5, N'héllo', 0xDEADBEEF, '2024-01-02 03:04:05.123', 1, N'ann');
         GO
         CREATE VIEW cheap AS SELECT id FROM item WHERE price < 10;
         GO",
    )
    .await;

    let report = session
        .run(
            "SELECT id, price, [the name], data, seen, ok FROM item",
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
            text("2024-01-02 03:04:05.123"),
            text("1"),
        ]]
    );
    if let Outcome::Rows { columns, .. } = outcome {
        assert_eq!(columns[1].kind, ColumnKind::Number);
        assert_eq!(columns[4].kind, ColumnKind::Temporal);
        assert_eq!(columns[5].kind, ColumnKind::Boolean);
    }

    // A statement without rows gives its row count.
    let report = session
        .run(
            "UPDATE item SET price = price WHERE id = 1",
            RunTarget::All,
            LIMITS,
        )
        .await;
    assert_eq!(
        report.statements[0].outcome,
        Outcome::Command { affected_rows: 1 }
    );

    // A syntax error has its position.
    let report = session
        .run("SELECT 1\nFORM item", RunTarget::All, LIMITS)
        .await;
    match &report.statements[0].outcome {
        Outcome::Failed { error, .. } => {
            assert_eq!(error.kind, QueryErrorKind::Database);
            assert_eq!(error.position, Some(15));
        }
        other => panic!("{other:?}"),
    }

    // A batch with variables runs to the GO line, and shows its first result.
    let report = session
        .run(
            "DECLARE @n int = 2;\nIF @n > 1\nBEGIN\n  SELECT @n AS n;\n  SELECT 3 AS m;\nEND\nGO",
            RunTarget::All,
            LIMITS,
        )
        .await;
    assert_eq!(report.statements.len(), 1);
    assert_eq!(rows(&report.statements[0].outcome).1, [[text("2")]]);
    assert!(
        report.statements[0]
            .messages
            .iter()
            .any(|message| message.contains("more than one result"))
    );

    // The catalog.
    let mut raw = adapter
        .connect(&profile, Some(&password()), Path::new("/"))
        .await
        .unwrap();
    let schemas = raw.schemas().await.unwrap();
    assert_eq!(schemas[0].name, "dbo");
    assert!(
        schemas
            .iter()
            .any(|schema| schema.name == "sys" && schema.is_system)
    );
    let relations = raw.relations("dbo").await.unwrap();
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
    let detail = raw.relation_detail("dbo", "item").await.unwrap();
    assert_eq!(detail.columns[0].data_type, "int identity");
    assert!(detail.columns[0].is_primary_key);
    assert_eq!(detail.columns[1].data_type, "decimal(10,2)");
    assert_eq!(detail.columns[1].default.as_deref(), Some("((0))"));
    assert!(
        detail
            .indexes
            .iter()
            .any(|index| index.definition.contains("INCLUDE ([price])"))
    );
    let kinds: Vec<ConstraintKind> = detail.constraints.iter().map(|c| c.kind).collect();
    assert!(kinds.contains(&ConstraintKind::PrimaryKey));
    assert!(kinds.contains(&ConstraintKind::ForeignKey));
    assert!(kinds.contains(&ConstraintKind::Check));
    assert!(raw.relation_detail("dbo", "nothing").await.is_err());

    // The plans.
    let estimate = raw
        .read_plan("SELECT * FROM item WHERE [the name] = N'x'", false)
        .await
        .unwrap();
    assert!(estimate.text.contains("ShowPlanXML"));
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
    assert!(plan.root.actual_rows.is_some());
    // The plan option is off again.
    let report = session
        .run("SELECT 42 AS answer", RunTarget::All, LIMITS)
        .await;
    assert_eq!(rows(&report.statements[0].outcome).1, [[text("42")]]);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn pages_a_cancel_and_the_query_timeout() {
    let (_container, mut profile) = start_server().await;
    let adapter = start_connector().await;
    let session = Arc::new(open(&adapter, &profile).await);
    run_ok(
        &session,
        "CREATE TABLE numbers (n int PRIMARY KEY);
         INSERT INTO numbers SELECT TOP 5000 ROW_NUMBER() OVER (ORDER BY a.object_id)
           FROM sys.all_objects a CROSS JOIN sys.all_objects b;",
    )
    .await;

    let report = session
        .run("SELECT n FROM numbers ORDER BY n", RunTarget::All, LIMITS)
        .await;
    let result = report.open_result.expect("the result stays open");
    assert_eq!(rows(&report.statements[0].outcome).1.len(), 500);
    let next = session.fetch(result, 500).await.unwrap();
    assert_eq!(next.rows[0][0].as_deref(), Some("501"));
    // The next statement closes the open result.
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
    let slow = "WAITFOR DELAY '00:00:30'; SELECT 1";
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
    let report = session.run("SELECT 1 AS one", RunTarget::All, LIMITS).await;
    assert_eq!(rows(&report.statements[0].outcome).1, [[text("1")]]);

    profile.query_timeout_secs = Some(1);
    let session = open(&adapter, &profile).await;
    let report = session.run(slow, RunTarget::All, LIMITS).await;
    match &report.statements[0].outcome {
        Outcome::Failed { error, .. } => assert_eq!(error.kind, QueryErrorKind::Timeout),
        other => panic!("{other:?}"),
    }
    let report = session.run("SELECT 2 AS two", RunTarget::All, LIMITS).await;
    assert_eq!(rows(&report.statements[0].outcome).1, [[text("2")]]);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn read_only_the_login_the_database_and_tls() {
    let (_container, profile) = start_server().await;
    let adapter = start_connector().await;
    let writer = open(&adapter, &profile).await;
    run_ok(&writer, "CREATE TABLE t (a int PRIMARY KEY)").await;

    let mut read_only = profile.clone();
    read_only.read_only = true;
    let session = open(&adapter, &read_only).await;
    for statement in [
        "INSERT INTO t VALUES (1)",
        "SELECT * INTO copy FROM t",
        "EXEC sp_who",
    ] {
        let report = session.run(statement, RunTarget::All, LIMITS).await;
        match &report.statements[0].outcome {
            Outcome::Failed { error, .. } => assert!(error.message.contains("read-only")),
            other => panic!("{statement}: {other:?}"),
        }
    }
    let report = session
        .run("SELECT count(*) FROM t", RunTarget::All, LIMITS)
        .await;
    assert_eq!(rows(&report.statements[0].outcome).1, [[text("0")]]);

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

    // SQL Server makes its own certificate. `require` encrypts without a check of it,
    // and `verify-full` refuses it.
    let session = open(&adapter, &profile).await;
    let report = session
        .run(
            "SELECT encrypt_option FROM sys.dm_exec_connections WHERE session_id = @@SPID",
            RunTarget::All,
            LIMITS,
        )
        .await;
    assert_eq!(rows(&report.statements[0].outcome).1, [[text("TRUE")]]);
    let mut plain = profile.clone();
    plain.tls_mode = TlsMode::Disable;
    assert!(
        adapter
            .test_connection(&plain, Some(&password()), Path::new("/"))
            .await
            .is_ok()
    );
    let mut verified = profile.clone();
    verified.tls_mode = TlsMode::VerifyFull;
    let error = adapter
        .test_connection(&verified, Some(&password()), Path::new("/"))
        .await
        .unwrap_err();
    assert_eq!(error.kind, ConnectErrorKind::Tls, "{error:?}");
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
           id int IDENTITY PRIMARY KEY,
           name nvarchar(10) NOT NULL,
           data varbinary(4),
           seen datetime
         );
         INSERT INTO item (name, data) VALUES (N'a', 0x01), (N'b', NULL);",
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
        .check_edit("SELECT TOP 100 id, name, data, seen FROM item", &names)
        .await
    {
        EditCheck::Editable { target } => target,
        EditCheck::ReadOnly { reason } => panic!("{reason}"),
    };
    assert_eq!(target.schema, "dbo");
    assert_eq!(target.read_only, [0]);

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
        "UPDATE [dbo].[item] SET [name] = N'it''s', [data] = 0xBEEF, [seen] = N'2024-05-06T07:08:09.5' WHERE [id] = N'1';"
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

    // A join cannot change.
    let check = raw
        .check_edit(
            "SELECT a.id FROM item a JOIN item b ON a.id = b.id",
            &["id".to_owned()],
        )
        .await;
    assert!(matches!(check, EditCheck::ReadOnly { .. }));
}

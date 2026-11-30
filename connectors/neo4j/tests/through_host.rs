//! Runs the connector program through the connector host against Neo4j in a Docker
//! container. These tests need Docker, as the PostgreSQL tests do:
//! `cargo test -p tabloxide-connector-neo4j -- --ignored`

use serde_json::Value as Json;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tabloxide_connector_host::{ConnectorProcess, EngineRegistry, MANIFEST_FILE, RemoteAdapter};
use tabloxide_core::{
    CellChange, ColumnKind, ConnectErrorKind, ConnectionProfile, DbAdapter, EditCheck, EditOutcome,
    Engine, Outcome, QueryErrorKind, QueryLanguage, QuerySession, RowChange, RunLimits, RunTarget,
    Secret, TlsMode,
};
use testcontainers_modules::testcontainers::core::{IntoContainerPort, WaitFor};
use testcontainers_modules::testcontainers::runners::AsyncRunner;
use testcontainers_modules::testcontainers::{ContainerAsync, GenericImage, ImageExt};

const IMAGE: &str = "neo4j";
const TAG: &str = "5.26-community";
const PORT: u16 = 7687;
const PASSWORD: &str = "test-password-1";
const LIMITS: RunLimits = RunLimits {
    page_rows: 500,
    buffered_rows: 1000,
};

type Server = ContainerAsync<GenericImage>;

/// Starts a server with the extra settings `env` and the files `files`.
async fn start_server(
    env: &[(&str, &str)],
    files: &[(&str, Vec<u8>)],
) -> (Server, ConnectionProfile) {
    let mut image = GenericImage::new(IMAGE, TAG)
        .with_exposed_port(PORT.tcp())
        .with_wait_for(WaitFor::message_on_stdout("Started."))
        .with_env_var("NEO4J_AUTH", format!("neo4j/{PASSWORD}"))
        .with_env_var("NEO4J_server_memory_heap_max__size", "512m")
        .with_env_var("NEO4J_server_memory_pagecache_size", "64m")
        .with_startup_timeout(Duration::from_secs(180));
    for (key, value) in env {
        image = image.with_env_var(*key, *value);
    }
    for (path, content) in files {
        image = image.with_copy_to(*path, content.clone());
    }
    let container = image.start().await.expect("the Neo4j container must start");
    let mut profile = ConnectionProfile::template();
    profile.engine = Engine::new("neo4j");
    profile.host = container.get_host().await.unwrap().to_string();
    profile.port = container.get_host_port_ipv4(PORT).await.unwrap();
    profile.user = "neo4j".to_owned();
    profile.tls_mode = TlsMode::Disable;
    profile.connect_timeout_secs = 10;
    (container, profile)
}

fn password() -> Secret {
    Secret::new(PASSWORD.to_owned())
}

async fn start_connector() -> RemoteAdapter {
    let program = Path::new(env!("CARGO_BIN_EXE_tabloxide-connector-neo4j"));
    let process = ConnectorProcess::start(program, &[], &[], "neo4j")
        .await
        .expect("the connector must start");
    RemoteAdapter::new(Arc::new(process))
}

async fn open(adapter: &RemoteAdapter, profile: &ConnectionProfile) -> QuerySession {
    let session = adapter
        .connect(profile, Some(&password()), Path::new("/"))
        .await
        .expect("the session must open");
    QuerySession::new(session, QueryLanguage::Cypher)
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

fn json(cell: &Option<String>) -> Json {
    serde_json::from_str(cell.as_deref().expect("a cell with a value")).expect("JSON")
}

/// The manifest does not tell if a connector gives execution plans. Thus the engine
/// list has this data only after the connector started. This test needs no Docker.
#[tokio::test(flavor = "multi_thread")]
async fn the_engine_list_has_the_data_of_the_connector() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("dev").join("neo4j");
    std::fs::create_dir_all(&folder).unwrap();
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join(MANIFEST_FILE);
    std::fs::copy(manifest, folder.join(MANIFEST_FILE)).unwrap();
    let program = Path::new(env!("CARGO_BIN_EXE_tabloxide-connector-neo4j"));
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
            .find(|entry| entry.info.engine.as_str() == "neo4j")
            .expect("the list must have the connector")
    };

    let before = entry(&registry);
    registry
        .adapter(&Engine::new("neo4j"))
        .await
        .expect("the connector must start");
    let after = entry(&registry);

    assert_eq!(before.info.display_name, "Neo4j");
    assert_eq!(before.info.language, QueryLanguage::Cypher);
    assert_eq!(before.info.default_port, Some(PORT));
    assert!(!before.info.capabilities.explain_plan);
    assert!(after.info.capabilities.explain_plan);
    assert!(after.info.capabilities.measured_plan);
}

/// A connection without a server fails with advice. This test needs no Docker.
#[tokio::test(flavor = "multi_thread")]
async fn a_port_without_a_server_is_not_reachable() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let mut profile = ConnectionProfile::template();
    profile.engine = Engine::new("neo4j");
    profile.host = "127.0.0.1".to_owned();
    profile.port = port;
    profile.connect_timeout_secs = 3;
    let adapter = start_connector().await;

    for mode in [TlsMode::Disable, TlsMode::Prefer, TlsMode::VerifyFull] {
        profile.tls_mode = mode;
        let error = adapter
            .test_connection(&profile, None, Path::new("/"))
            .await
            .unwrap_err();
        assert_eq!(
            error.kind,
            ConnectErrorKind::Unreachable,
            "{mode:?} {error:?}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn statements_graph_values_and_the_catalog_through_the_connector() {
    let (_container, profile) = start_server(&[], &[]).await;
    let adapter = start_connector().await;
    let session = open(&adapter, &profile).await;
    let version = &session.server_info().version;
    assert!(
        version.starts_with("5.26.") && version.ends_with(" Community"),
        "{version}"
    );

    // A change gives its counters as a message.
    let report = session
        .run(
            "CREATE (a:Person {name: 'Ann', born: 1964})-[:ACTED_IN {roles: ['Neo']}]->(m:Movie {title: 'The Matrix', released: 1999}),\n\
             (b:Person {name: 'Bob'})-[:ACTED_IN]->(m);\n\
             CREATE INDEX person_name FOR (p:Person) ON (p.name);\n\
             CREATE CONSTRAINT movie_title FOR (m:Movie) REQUIRE m.title IS UNIQUE",
            RunTarget::All,
            LIMITS,
        )
        .await;
    assert_eq!(report.statements.len(), 3, "{report:?}");
    match &report.statements[0].outcome {
        Outcome::Command { affected_rows } => assert!(*affected_rows >= 3, "{affected_rows}"),
        other => panic!("{other:?}"),
    }
    assert!(
        report.statements[0]
            .messages
            .iter()
            .any(|message| message.contains("3 nodes created")),
        "{:?}",
        report.statements[0].messages
    );

    // Nodes, relationships, and paths are JSON. Scalars have the text of Cypher.
    let report = session
        .run(
            "MATCH p = (a:Person {name: 'Ann'})-[r:ACTED_IN]->(m) RETURN a, r, m, p, a.born AS born, 1.0 AS f, date('2024-01-02') AS d, null AS nothing",
            RunTarget::All,
            LIMITS,
        )
        .await;
    let Outcome::Rows {
        columns,
        rows: found,
        ..
    } = &report.statements[0].outcome
    else {
        panic!("{report:?}")
    };
    let types: Vec<&str> = columns
        .iter()
        .map(|column| column.type_name.as_deref().unwrap())
        .collect();
    assert_eq!(
        types,
        [
            "NODE",
            "RELATIONSHIP",
            "NODE",
            "PATH",
            "INTEGER",
            "FLOAT",
            "DATE",
            "NULL"
        ]
    );
    assert_eq!(columns[0].kind, ColumnKind::Json);
    let row = &found[0];
    let ann = json(&row[0]);
    let acted_in = json(&row[1]);
    let matrix = json(&row[2]);
    let path = json(&row[3]);
    assert_eq!(ann["labels"], serde_json::json!(["Person"]));
    assert_eq!(ann["properties"]["name"], "Ann");
    assert!(
        ann["id"].as_str().unwrap().starts_with("4:"),
        "an element id of Neo4j 5"
    );
    assert_eq!(acted_in["type"], "ACTED_IN");
    assert_eq!(acted_in["start"], ann["id"]);
    assert_eq!(acted_in["end"], matrix["id"]);
    assert_eq!(path["relationships"][0]["start"], ann["id"]);
    assert_eq!(
        row[4..],
        [text("1964"), text("1.0"), text("2024-01-02"), None]
    );

    // A syntax error has its position in the script.
    let report = session
        .run("RETURN 1;\nRETURN 1 AS", RunTarget::All, LIMITS)
        .await;
    match &report.statements[1].outcome {
        Outcome::Failed { error, location } => {
            assert_eq!(error.kind, QueryErrorKind::Database);
            assert_eq!(
                error.code.as_deref(),
                Some("Neo.ClientError.Statement.SyntaxError")
            );
            assert_eq!(error.position, Some(12), "{error:?}");
            assert!(location.is_some());
        }
        other => panic!("{other:?}"),
    }
    // The session runs a statement after a failure.
    let report = session.run("RETURN 2 AS two", RunTarget::All, LIMITS).await;
    assert_eq!(rows(&report.statements[0].outcome).1, [[text("2")]]);

    // A warning of the server is a message of the statement.
    let report = session
        .run("MATCH (n:NoSuchLabel) RETURN n", RunTarget::All, LIMITS)
        .await;
    assert!(rows(&report.statements[0].outcome).1.is_empty());
    assert!(
        report.statements[0]
            .messages
            .iter()
            .any(|message| message.contains("NoSuchLabel")),
        "{:?}",
        report.statements[0].messages
    );

    // The catalog: the labels, the types, their properties, indexes, and constraints.
    let schemas: Vec<String> = session
        .schemas()
        .await
        .unwrap()
        .into_iter()
        .map(|schema| schema.name)
        .collect();
    assert_eq!(schemas, ["nodes", "relationships"]);
    let labels: Vec<String> = session
        .relations("nodes")
        .await
        .unwrap()
        .into_iter()
        .map(|relation| relation.name)
        .collect();
    assert_eq!(labels, ["Movie", "Person"]);
    let types: Vec<String> = session
        .relations("relationships")
        .await
        .unwrap()
        .into_iter()
        .map(|relation| relation.name)
        .collect();
    assert_eq!(types, ["ACTED_IN"]);
    let person = session.relation_detail("nodes", "Person").await.unwrap();
    assert!(person.columns_from_sample);
    let born = person
        .columns
        .iter()
        .find(|column| column.name == "born")
        .unwrap();
    assert_eq!(born.data_type, "INTEGER");
    assert!(
        person
            .indexes
            .iter()
            .any(|index| index.name == "person_name"),
        "{:?}",
        person.indexes
    );
    let movie = session.relation_detail("nodes", "Movie").await.unwrap();
    assert!(
        movie
            .constraints
            .iter()
            .any(|constraint| constraint.name == "movie_title"),
        "{:?}",
        movie.constraints
    );
    let acted_in = session
        .relation_detail("relationships", "ACTED_IN")
        .await
        .unwrap();
    assert!(acted_in.columns.iter().any(|column| column.name == "roles"));
    assert!(
        acted_in
            .constraints
            .iter()
            .any(|item| item.definition == "(:Person)-[:ACTED_IN]->(:Movie)"),
        "{:?}",
        acted_in.constraints
    );

    // "Show rows" of a label and of a type.
    let sample = session
        .sample("nodes", "Person", 1)
        .await
        .expect("a sample");
    assert_eq!(rows(&sample.outcome).1.len(), 1);
    let sample = session
        .sample("relationships", "ACTED_IN", 5)
        .await
        .expect("a sample");
    let (names, found) = rows(&sample.outcome);
    assert_eq!(names, ["a", "r", "b"]);
    assert_eq!(found.len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn a_large_result_stays_open_and_comes_in_pages() {
    let (_container, profile) = start_server(&[], &[]).await;
    let adapter = start_connector().await;
    let session = open(&adapter, &profile).await;

    let report = session
        .run(
            "UNWIND range(1, 30000) AS x RETURN x",
            RunTarget::All,
            LIMITS,
        )
        .await;
    let result = report.open_result.expect("the result stays open");
    let mut fetched = rows(&report.statements[0].outcome).1.len();
    assert_eq!(fetched, 500);
    let next = session.fetch(result, 500).await.unwrap();
    assert_eq!(next.rows[0][0].as_deref(), Some("501"));
    fetched += next.rows.len();
    let last = loop {
        let page = session.fetch(result, 5000).await.unwrap();
        assert!(page.error.is_none(), "{:?}", page.error);
        fetched += page.rows.len();
        if page.is_complete {
            break page;
        }
    };
    assert_eq!(fetched, 30_000);
    assert_eq!(last.total_rows, Some(30_000));

    // A result that the user closes early does not stop the next statement.
    let report = session
        .run(
            "UNWIND range(1, 30000) AS x RETURN x",
            RunTarget::All,
            LIMITS,
        )
        .await;
    session
        .close_result(report.open_result.expect("open"))
        .await;
    let report = session.run("RETURN 3", RunTarget::All, LIMITS).await;
    assert_eq!(rows(&report.statements[0].outcome).1, [[text("3")]]);
}

/// Ends the open transactions of the statement `start` from a second session.
async fn terminate(adapter: &RemoteAdapter, profile: &ConnectionProfile, start: &str) {
    let admin = open(adapter, profile).await;
    let statement = format!(
        "SHOW TRANSACTIONS YIELD transactionId AS id, currentQuery \
         WHERE currentQuery STARTS WITH '{start}' TERMINATE TRANSACTIONS id YIELD message RETURN message"
    );
    let report = admin.run(&statement, RunTarget::All, LIMITS).await;
    let (_, found) = rows(&report.statements[0].outcome);
    assert_eq!(found.len(), 1, "one transaction must end: {found:?}");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn a_result_that_the_server_ended_does_not_stop_the_session() {
    let (_container, profile) = start_server(&[], &[]).await;
    let adapter = start_connector().await;
    let session = open(&adapter, &profile).await;

    // The next pages of a result that a different session ended. Neo4j can give a
    // failure or the rest of the rows, as the time of the end gives. After each,
    // the session works.
    let report = session
        .run(
            "UNWIND range(1, 40000) AS x RETURN x",
            RunTarget::All,
            LIMITS,
        )
        .await;
    let result = report.open_result.expect("the result stays open");
    terminate(&adapter, &profile, "UNWIND range(1, 40000)").await;
    loop {
        let page = session
            .fetch(result, 10_000)
            .await
            .expect("the result is open");
        if let Some(error) = page.error {
            assert_ne!(error.kind, QueryErrorKind::ConnectionLost, "{error:?}");
            break;
        }
        if page.is_complete {
            break;
        }
    }
    let report = session.run("RETURN 1", RunTarget::All, LIMITS).await;
    assert_eq!(
        rows(&report.statements[0].outcome).1,
        [[text("1")]],
        "the session works"
    );

    // The close of such a result does not stop the next statements either.
    let report = session
        .run(
            "UNWIND range(1, 50000) AS x RETURN x",
            RunTarget::All,
            LIMITS,
        )
        .await;
    let result = report.open_result.expect("the result stays open");
    terminate(&adapter, &profile, "UNWIND range(1, 50000)").await;
    session.close_result(result).await;
    for _ in 0..2 {
        let report = session.run("RETURN 2", RunTarget::All, LIMITS).await;
        assert_eq!(
            rows(&report.statements[0].outcome).1,
            [[text("2")]],
            "the session works"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn a_statement_stops_at_a_cancel_and_at_the_query_timeout() {
    let (_container, mut profile) = start_server(&[], &[]).await;
    let adapter = start_connector().await;
    let slow = "UNWIND range(1, 1000000000) AS x WITH x WHERE x = -1 RETURN x";

    let session = Arc::new(open(&adapter, &profile).await);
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
    let report = session.run("RETURN 1", RunTarget::All, LIMITS).await;
    assert_eq!(rows(&report.statements[0].outcome).1, [[text("1")]]);

    profile.query_timeout_secs = Some(1);
    let session = open(&adapter, &profile).await;
    let report = session.run(slow, RunTarget::All, LIMITS).await;
    match &report.statements[0].outcome {
        Outcome::Failed { error, .. } => {
            assert_eq!(error.kind, QueryErrorKind::Timeout, "{error:?}")
        }
        other => panic!("{other:?}"),
    }
    let report = session.run("RETURN 1", RunTarget::All, LIMITS).await;
    assert_eq!(rows(&report.statements[0].outcome).1, [[text("1")]]);

    // The query timeout is the limit for the start of a result. A page after it works.
    let report = session
        .run(
            "UNWIND range(1, 30000) AS x RETURN x",
            RunTarget::All,
            LIMITS,
        )
        .await;
    let result = report.open_result.expect("the result stays open");
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let page = session
        .fetch(result, 500)
        .await
        .expect("the result is open");
    assert!(page.error.is_none(), "{:?}", page.error);
    assert_eq!(page.rows.len(), 500);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn the_plan_comes_in_the_common_form() {
    let (_container, profile) = start_server(&[], &[]).await;
    let adapter = start_connector().await;
    let session = open(&adapter, &profile).await;
    session
        .run(
            "UNWIND range(1, 50) AS i CREATE (:Movie {released: 1950 + i})",
            RunTarget::All,
            LIMITS,
        )
        .await;
    let statement = "MATCH (m:Movie) WHERE m.released = 1999 RETURN m;";

    let estimate = session.read_plan(statement, false).await.unwrap();
    let measured = session.read_plan(statement, true).await.unwrap();

    assert_eq!(
        estimate.statement,
        "EXPLAIN MATCH (m:Movie) WHERE m.released = 1999 RETURN m"
    );
    assert!(estimate.text.contains("Planner COST"), "{}", estimate.text);
    let common = estimate.plan.expect("a plan in the common form");
    assert!(!common.is_measured);
    assert_eq!(common.root.operation, "ProduceResults");
    assert!(
        common
            .hints
            .iter()
            .any(|hint| hint.title == "No index for the filter"),
        "{:?}",
        common.hints
    );

    assert!(measured.statement.starts_with("PROFILE "));
    let common = measured.plan.expect("a measured plan");
    assert!(common.is_measured);
    assert_eq!(common.root.actual_rows, Some(1.0));
    assert!(
        common
            .totals
            .iter()
            .any(|field| field.name == "Total database hits")
    );

    let error = session
        .read_plan("MATCH (n) RETURN", false)
        .await
        .unwrap_err();
    assert_eq!(error.kind, QueryErrorKind::Database);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn a_read_only_connection_refuses_writes() {
    let (_container, mut profile) = start_server(&[], &[]).await;
    profile.read_only = true;
    // `prefer` uses a plain connection for a server without TLS.
    profile.tls_mode = TlsMode::Prefer;
    let adapter = start_connector().await;
    let session = open(&adapter, &profile).await;
    for mode in [TlsMode::Require, TlsMode::VerifyFull] {
        let mut with_tls = profile.clone();
        with_tls.tls_mode = mode;
        let error = adapter
            .test_connection(&with_tls, Some(&password()), Path::new("/"))
            .await
            .unwrap_err();
        assert_ne!(
            error.kind,
            ConnectErrorKind::Authentication,
            "{mode:?}: no password without TLS"
        );
    }

    let report = session
        .run(
            "MATCH (n) RETURN count(n);\nCREATE (n:Person) RETURN n",
            RunTarget::All,
            LIMITS,
        )
        .await;

    assert!(matches!(report.statements[0].outcome, Outcome::Rows { .. }));
    match &report.statements[1].outcome {
        Outcome::Failed { error, .. } => assert!(error.message.contains("read-only"), "{error:?}"),
        other => panic!("{other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn the_server_checks_the_password_and_the_database() {
    let (_container, mut profile) = start_server(&[], &[]).await;
    let adapter = start_connector().await;
    let test = |profile: ConnectionProfile, password: Secret| {
        let adapter = &adapter;
        async move {
            adapter
                .test_connection(&profile, Some(&password), Path::new("/"))
                .await
        }
    };

    let wrong = test(profile.clone(), Secret::new("wrong-password".to_owned()))
        .await
        .unwrap_err();
    let right = test(profile.clone(), password()).await;
    profile.database = "nodb".to_owned();
    let no_database = test(profile, password()).await.unwrap_err();

    assert_eq!(wrong.kind, ConnectErrorKind::Authentication, "{wrong:?}");
    assert!(!wrong.detail.contains("wrong-password"));
    assert!(right.is_ok(), "{right:?}");
    assert_eq!(
        no_database.kind,
        ConnectErrorKind::DatabaseNotFound,
        "{no_database:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn a_server_that_stops_in_a_result_is_a_lost_connection() {
    let (container, profile) = start_server(&[], &[]).await;
    let adapter = start_connector().await;
    let session = open(&adapter, &profile).await;
    let report = session
        .run(
            "UNWIND range(1, 100000000) AS x RETURN x",
            RunTarget::All,
            LIMITS,
        )
        .await;
    let result = report.open_result.expect("the result stays open");

    container.stop().await.expect("the container must stop");
    let mut pages = 0;
    let error = loop {
        let page = session
            .fetch(result, 10_000)
            .await
            .expect("the result is open");
        if let Some(error) = page.error {
            break error;
        }
        assert!(
            !page.is_complete,
            "a result that is not complete must not end"
        );
        pages += 1;
        assert!(pages < 10_000, "the failure must come");
    };

    assert_eq!(error.kind, QueryErrorKind::ConnectionLost, "{error:?}");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn the_tls_mode_selects_encryption_and_the_certificate_check() {
    let certificate = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let (_container, profile) = start_server(
        &[
            ("NEO4J_dbms_ssl_policy_bolt_enabled", "true"),
            ("NEO4J_dbms_ssl_policy_bolt_base__directory", "/ssl/bolt"),
            ("NEO4J_dbms_ssl_policy_bolt_private__key", "private.key"),
            (
                "NEO4J_dbms_ssl_policy_bolt_public__certificate",
                "public.crt",
            ),
            ("NEO4J_dbms_ssl_policy_bolt_client__auth", "NONE"),
            ("NEO4J_server_bolt_tls__level", "REQUIRED"),
        ],
        &[
            ("/ssl/bolt/public.crt", certificate.cert.pem().into_bytes()),
            (
                "/ssl/bolt/private.key",
                certificate.signing_key.serialize_pem().into_bytes(),
            ),
            ("/ssl/bolt/trusted/.keep", Vec::new()),
            ("/ssl/bolt/revoked/.keep", Vec::new()),
        ],
    )
    .await;
    let adapter = start_connector().await;
    let test = |mode: TlsMode| {
        let mut profile = profile.clone();
        profile.tls_mode = mode;
        let adapter = &adapter;
        async move {
            adapter
                .test_connection(&profile, Some(&password()), Path::new("/"))
                .await
        }
    };

    let require = test(TlsMode::Require).await;
    let prefer = test(TlsMode::Prefer).await;
    let verify = test(TlsMode::VerifyFull).await.unwrap_err();
    let disable = test(TlsMode::Disable).await;

    require.expect("`require` accepts a certificate that the computer does not trust");
    // A wrong password after TLS opened is the final answer. A plain connection to
    // this server gives a different error.
    let mut wrong = profile.clone();
    wrong.tls_mode = TlsMode::Prefer;
    let refused = adapter
        .test_connection(
            &wrong,
            Some(&Secret::new("wrong-password".to_owned())),
            Path::new("/"),
        )
        .await
        .unwrap_err();
    assert_eq!(
        refused.kind,
        ConnectErrorKind::Authentication,
        "{refused:?}"
    );
    prefer.expect("`prefer` uses TLS when the server has it");
    assert_eq!(verify.kind, ConnectErrorKind::Tls, "{verify:?}");
    assert!(
        disable.is_err(),
        "a server that requires TLS refuses a plain connection"
    );

    let mut with_tls = profile.clone();
    with_tls.tls_mode = TlsMode::Require;
    let session = open(&adapter, &with_tls).await;
    let report = session
        .run("RETURN 'tls' AS t", RunTarget::All, LIMITS)
        .await;
    assert_eq!(rows(&report.statements[0].outcome).1, [[text("tls")]]);
}

async fn first_rows(session: &QuerySession, statement: &str) -> Vec<Vec<Option<String>>> {
    let report = session.run(statement, RunTarget::All, LIMITS).await;
    rows(&report.statements[0].outcome).1
}

fn set(column: u32, value: &str) -> CellChange {
    CellChange {
        column,
        value: Some(value.to_owned()),
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn nodes_change_in_the_grid_in_one_transaction() {
    let (_container, profile) = start_server(&[], &[]).await;
    let adapter = start_connector().await;
    let session = open(&adapter, &profile).await;
    session
        .run(
            "CREATE (:Person {name: 'Ada', born: 1815, since: date('2020-01-01')}), \
             (:Person {name: 'Alan', born: 1912})-[:KNOWS]->(:Person {name: 'Kurt', born: 1906})",
            RunTarget::All,
            LIMITS,
        )
        .await;
    let statement =
        "MATCH (p:Person) RETURN elementId(p) AS id, p.name, p.born, p.since ORDER BY p.name";
    let report = session.run(statement, RunTarget::All, LIMITS).await;
    let (columns, before) = rows(&report.statements[0].outcome);
    let target = match session.check_edit(statement, &columns).await {
        EditCheck::Editable { target } => target,
        EditCheck::ReadOnly { reason } => panic!("{reason}"),
    };
    assert_eq!(target.read_only, [0]);
    let id = |row: usize| before[row][0].clone().unwrap();

    let changes = vec![
        RowChange::Update {
            key: vec![id(0)],
            cells: vec![set(2, "1816"), set(3, "2021-02-03")],
        },
        RowChange::Insert {
            cells: vec![set(1, "Grace"), set(2, "1906")],
        },
    ];
    let shown = session.edit_statements(&target, &changes).await.unwrap();
    assert!(shown[0].contains("v.`born` = 1816"), "{shown:?}");
    assert!(
        shown[0].contains("v.`since` = date('2021-02-03')"),
        "{shown:?}"
    );
    assert!(shown[1].starts_with("CREATE (v:`Person`)"), "{shown:?}");
    assert!(
        shown
            .iter()
            .all(|text| text.ends_with(';') && !text.ends_with(";;")),
        "{shown:?}"
    );
    let outcome = session.apply_edits(&target, &changes).await;
    let EditOutcome::Committed { rows: changed } = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(
        changed[0].as_ref().unwrap()[1..],
        [text("Ada"), text("1816"), text("2021-02-03")]
    );
    assert_eq!(
        changed[1].as_ref().unwrap()[1..3],
        [text("Grace"), text("1906")]
    );
    let types = first_rows(
        &session,
        "MATCH (p:Person {name: 'Ada'}) RETURN valueType(p.born), valueType(p.since)",
    )
    .await;
    assert_eq!(types[0], [text("INTEGER NOT NULL"), text("DATE NOT NULL")]);

    // Alan has a relationship. Its delete fails, and the change before it goes back.
    let failing = vec![
        RowChange::Update {
            key: vec![id(0)],
            cells: vec![set(1, "Ada King")],
        },
        RowChange::Delete { key: vec![id(1)] },
    ];
    let outcome = session.apply_edits(&target, &failing).await;
    let EditOutcome::Failed {
        change,
        error,
        committed,
    } = outcome
    else {
        panic!("{outcome:?}");
    };
    assert_eq!(change, Some(1));
    assert!(error.message.contains("1 relationship."), "{error:?}");
    assert!(committed.is_empty());
    let names = first_rows(&session, "MATCH (p:Person) RETURN p.name ORDER BY p.name").await;
    assert_eq!(
        names,
        [
            [text("Ada")],
            [text("Alan")],
            [text("Grace")],
            [text("Kurt")]
        ]
    );

    // A node column: its JSON changes the properties and the labels.
    let statement = "MATCH (n:Person) WHERE n.name = 'Kurt' RETURN n";
    let report = session.run(statement, RunTarget::All, LIMITS).await;
    let (columns, kurt) = rows(&report.statements[0].outcome);
    let EditCheck::Editable { target } = session.check_edit(statement, &columns).await else {
        panic!("read-only");
    };
    let mut node = json(&kurt[0][0]);
    node["labels"] = serde_json::json!(["Person", "Logician"]);
    node["properties"]["born"] = serde_json::json!(1907);
    let changes = vec![
        RowChange::Update {
            key: vec![kurt[0][0].clone().unwrap()],
            cells: vec![CellChange {
                column: 0,
                value: Some(node.to_string()),
            }],
        },
        RowChange::Insert { cells: vec![] },
    ];
    let outcome = session.apply_edits(&target, &changes).await;
    let EditOutcome::Committed { rows: changed } = outcome else {
        panic!("{outcome:?}");
    };
    let changed = json(&changed[0].as_ref().unwrap()[0]);
    assert_eq!(changed["labels"], serde_json::json!(["Person", "Logician"]));
    assert_eq!(changed["properties"]["born"], 1907);
    let count = first_rows(&session, "MATCH (n:Person) RETURN count(n)").await;
    assert_eq!(count[0], [text("5")]);

    // An element id that is gone finds no node.
    let gone = vec![RowChange::Delete {
        key: vec![r#"{"id":"4:00000000-0000-0000-0000-000000000000:999"}"#.to_owned()],
    }];
    let outcome = session.apply_edits(&target, &gone).await;
    match outcome {
        EditOutcome::Failed { change, error, .. } => {
            assert_eq!(change, Some(0));
            assert!(error.message.contains("not in the database"), "{error:?}");
        }
        other => panic!("{other:?}"),
    }
    let other = session
        .check_edit("MATCH (a)-[r]->(b) RETURN a, r, b", &columns)
        .await;
    assert!(matches!(other, EditCheck::ReadOnly { .. }));
}

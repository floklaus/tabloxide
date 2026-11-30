//! Runs the connector program through the connector host against InfluxDB 3 Core in
//! a Docker container. These tests need Docker, as the PostgreSQL tests do:
//! `cargo test -p tabloxide-connector-influxdb -- --ignored`

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tabloxide_connector_host::{ConnectorProcess, EngineRegistry, MANIFEST_FILE, RemoteAdapter};
use tabloxide_core::{
    CellChange, ColumnKind, ConnectErrorKind, ConnectionProfile, DbAdapter, EditCheck, EditOutcome,
    Engine, Outcome, QueryErrorKind, QueryLanguage, QuerySession, RowChange, RunLimits, RunTarget,
    Secret, TlsMode,
};
use testcontainers_modules::testcontainers::core::{ExecCommand, IntoContainerPort, WaitFor};
use testcontainers_modules::testcontainers::runners::AsyncRunner;
use testcontainers_modules::testcontainers::{ContainerAsync, GenericImage, ImageExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const IMAGE: &str = "influxdb";
const TAG: &str = "3-core";
const PORT: u16 = 8181;
const READY: &str = "startup time";
/// A database that each InfluxDB 3 Core server has.
const INTERNAL_DATABASE: &str = "_internal";
const LIMITS: RunLimits = RunLimits {
    page_rows: 500,
    buffered_rows: 1000,
};

type Server = ContainerAsync<GenericImage>;

/// Starts a server with the options `options` after `influxdb3 serve`.
async fn start_server(options: &[&str], files: &[(&str, Vec<u8>)]) -> (Server, ConnectionProfile) {
    let mut command = vec![
        "influxdb3",
        "serve",
        "--node-id",
        "test",
        "--object-store",
        "memory",
    ];
    command.extend(options);
    let mut image = GenericImage::new(IMAGE, TAG)
        .with_exposed_port(PORT.tcp())
        .with_wait_for(WaitFor::message_on_stdout(READY))
        .with_cmd(command);
    for (path, content) in files {
        image = image.with_copy_to(*path, content.clone());
    }
    let container = image
        .start()
        .await
        .expect("the InfluxDB container must start");
    let mut profile = ConnectionProfile::template();
    profile.engine = Engine::new("influxdb");
    profile.host = container.get_host().await.unwrap().to_string();
    profile.port = container.get_host_port_ipv4(PORT).await.unwrap();
    profile.database = "sensors".to_owned();
    profile.tls_mode = TlsMode::Disable;
    profile.connect_timeout_secs = 10;
    (container, profile)
}

/// Sends one HTTP request without TLS and returns the status code.
async fn post(profile: &ConnectionProfile, path: &str, content_type: &str, body: &str) -> u16 {
    let mut stream = tokio::net::TcpStream::connect((profile.host.as_str(), profile.port))
        .await
        .expect("the HTTP port must answer");
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {}:{}\r\nContent-Type: {content_type}\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        profile.host,
        profile.port,
        body.len()
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).await.unwrap();
    answer
        .split_whitespace()
        .nth(1)
        .and_then(|status| status.parse().ok())
        .unwrap_or_else(|| panic!("not an HTTP answer: {answer}"))
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

/// Makes the database `sensors` with the measurement `home` (4 points, one with a
/// field without a value) and the measurement `cpu` (`cpu_points` points).
async fn seed(profile: &ConnectionProfile, cpu_points: u64) {
    let status = post(
        profile,
        "/api/v3/configure/database",
        "application/json",
        r#"{"db":"sensors"}"#,
    )
    .await;
    assert_eq!(status, 200, "the database must be made");
    let now = now_secs();
    let mut lines = format!(
        "home,room=Kitchen temp=22.5,co=0i,ok=true,note=\"fine\" {}\n\
         home,room=Kitchen temp=22.7,co=1i,ok=true {}\n\
         home,room=Living\\ Room temp=21.4,co=0i,ok=false {}\n\
         home,room=Living\\ Room temp=21.8,co=4i,ok=true {}\n",
        now - 120,
        now - 60,
        now - 120,
        now - 60
    );
    for index in 0..cpu_points {
        lines.push_str(&format!(
            "cpu,host=h{} usage={} {}\n",
            index % 50,
            index % 100,
            now - 3600 - index
        ));
    }
    let status = post(
        profile,
        "/api/v3/write_lp?db=sensors&precision=second",
        "text/plain",
        &lines,
    )
    .await;
    assert_eq!(status, 204, "the points must be written");
}

async fn start_connector() -> RemoteAdapter {
    let program = Path::new(env!("CARGO_BIN_EXE_tabloxide-connector-influxdb"));
    let process = ConnectorProcess::start(program, &[], &[], "influxdb")
        .await
        .expect("the connector must start");
    RemoteAdapter::new(Arc::new(process))
}

async fn open(
    adapter: &RemoteAdapter,
    profile: &ConnectionProfile,
    token: Option<&Secret>,
) -> QuerySession {
    let session = adapter
        .connect(profile, token, Path::new("/"))
        .await
        .expect("the session must open");
    QuerySession::new(session, QueryLanguage::Sql)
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

/// The manifest does not tell if a connector gives execution plans. Thus the engine
/// list has this data only after the connector started. This test needs no Docker.
#[tokio::test(flavor = "multi_thread")]
async fn the_engine_list_has_the_data_of_the_connector() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("dev").join("influxdb");
    std::fs::create_dir_all(&folder).unwrap();
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join(MANIFEST_FILE);
    std::fs::copy(manifest, folder.join(MANIFEST_FILE)).unwrap();
    let program = Path::new(env!("CARGO_BIN_EXE_tabloxide-connector-influxdb"));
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
            .find(|entry| entry.info.engine.as_str() == "influxdb")
            .expect("the list must have the connector")
    };

    let before = entry(&registry);
    registry
        .adapter(&Engine::new("influxdb"))
        .await
        .expect("the connector must start");
    let after = entry(&registry);

    assert_eq!(before.info.display_name, "InfluxDB 3");
    assert_eq!(before.info.language, QueryLanguage::Sql);
    assert_eq!(before.info.default_port, Some(PORT));
    assert!(!before.info.capabilities.explain_plan);
    assert!(after.info.capabilities.explain_plan);
    assert!(after.info.capabilities.measured_plan);
    assert!(after.info.capabilities.cancel);
}

/// A connection without a server fails with advice. This test needs no Docker.
#[tokio::test(flavor = "multi_thread")]
async fn a_port_without_a_server_is_not_reachable() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let mut profile = ConnectionProfile::template();
    profile.engine = Engine::new("influxdb");
    profile.host = "127.0.0.1".to_owned();
    profile.port = port;
    profile.database = "sensors".to_owned();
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

/// InfluxDB 1 and 2 answer with HTTP/1.1 and have no Arrow Flight. The failure tells
/// the user that the connector needs InfluxDB 3. This test needs no Docker.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_without_http2_is_not_influxdb_3() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut buffer = [0_u8; 1024];
            let _ = stream.read(&mut buffer).await;
            let _ = stream
                .write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n")
                .await;
        }
    });
    let mut profile = ConnectionProfile::template();
    profile.engine = Engine::new("influxdb");
    profile.host = "127.0.0.1".to_owned();
    profile.port = port;
    profile.database = "sensors".to_owned();
    profile.connect_timeout_secs = 3;
    let adapter = start_connector().await;

    for mode in [TlsMode::Disable, TlsMode::Prefer] {
        profile.tls_mode = mode;
        let error = adapter
            .test_connection(&profile, Some(&Secret::new("apiv3_s3cret")), Path::new("/"))
            .await
            .unwrap_err();
        assert!(
            error.detail.contains("does not connect to InfluxDB 1 or 2"),
            "{mode:?} {error:?}"
        );
        assert!(!error.detail.contains("apiv3_s3cret"));
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn statements_results_and_the_catalog_through_the_connector() {
    let (_container, profile) = start_server(&["--without-auth"], &[]).await;
    seed(&profile, 10).await;
    let adapter = start_connector().await;
    let session = open(&adapter, &profile, None).await;

    // The version has the product: the user sees "InfluxDB 3 Core 3.x".
    let version = &session.server_info().version;
    assert!(version.starts_with("Core 3."), "{version}");

    // A statement with a tag, a field of each type, the time, and a NULL.
    let report = session
        .run(
            "SELECT time, room, temp, co, ok, note FROM home ORDER BY room, time;",
            RunTarget::All,
            LIMITS,
        )
        .await;
    assert_eq!(report.statements.len(), 1, "{report:?}");
    let (names, found) = rows(&report.statements[0].outcome);
    assert_eq!(names, ["time", "room", "temp", "co", "ok", "note"]);
    assert_eq!(found.len(), 4);
    assert_eq!(
        found[0][1..],
        [
            text("Kitchen"),
            text("22.5"),
            text("0"),
            text("true"),
            text("fine")
        ]
    );
    assert_eq!(found[1][5], None, "a field without a value is NULL");
    assert_eq!(found[3][1], text("Living Room"));
    let Outcome::Rows { columns, .. } = &report.statements[0].outcome else {
        unreachable!()
    };
    let kinds: Vec<ColumnKind> = columns.iter().map(|column| column.kind).collect();
    assert_eq!(
        kinds,
        [
            ColumnKind::Temporal,
            ColumnKind::Text,
            ColumnKind::Number,
            ColumnKind::Number,
            ColumnKind::Boolean,
            ColumnKind::Text,
        ]
    );

    // Two statements of one script, and a result without rows.
    let report = session
        .run(
            "SELECT count(*) FROM cpu;\nSELECT * FROM home WHERE room = 'Attic'",
            RunTarget::All,
            LIMITS,
        )
        .await;
    assert_eq!(rows(&report.statements[0].outcome).1, [[text("10")]]);
    let (names, found) = rows(&report.statements[1].outcome);
    assert!(found.is_empty());
    assert!(
        names.contains(&"temp".to_owned()),
        "an empty result has its columns"
    );

    // A syntax error has its position in the script.
    let report = session
        .run("SELECT 1;\nSELECT temp FORM home", RunTarget::All, LIMITS)
        .await;
    match &report.statements[1].outcome {
        Outcome::Failed { error, location } => {
            assert_eq!(error.kind, QueryErrorKind::Database, "{error:?}");
            assert!(error.position.is_some(), "{error:?}");
            assert!(location.is_some());
        }
        other => panic!("{other:?}"),
    }

    // A table that does not exist, and a statement that changes data.
    let report = session
        .run(
            "SELECT * FROM nope;\nDELETE FROM home",
            RunTarget::All,
            LIMITS,
        )
        .await;
    for (statement, word) in report.statements.iter().zip(["nope", "not supported"]) {
        match &statement.outcome {
            Outcome::Failed { error, .. } => {
                assert_eq!(error.kind, QueryErrorKind::Database);
                assert!(error.message.contains(word), "{}", error.message);
            }
            other => panic!("{other:?}"),
        }
    }

    // The catalog.
    let schemas = session.schemas().await.unwrap();
    assert_eq!(schemas[0].name, "iox");
    assert!(!schemas[0].is_system);
    assert!(
        schemas
            .iter()
            .any(|schema| schema.name == "system" && schema.is_system)
    );
    let relations = session.relations("iox").await.unwrap();
    let names: Vec<&str> = relations
        .iter()
        .map(|relation| relation.name.as_str())
        .collect();
    assert_eq!(names, ["cpu", "home"]);
    let detail = session.relation_detail("iox", "home").await.unwrap();
    let column = |name: &str| {
        detail
            .columns
            .iter()
            .find(|column| column.name == name)
            .unwrap_or_else(|| panic!("no column {name}"))
    };
    assert!(
        column("room").data_type.ends_with(", tag"),
        "{}",
        column("room").data_type
    );
    assert!(column("room").is_primary_key);
    assert!(column("time").data_type.ends_with(", time"));
    assert!(column("time").is_primary_key);
    assert!(!column("time").is_nullable);
    assert!(column("temp").data_type.ends_with(", field"));
    assert!(!column("temp").is_primary_key);
    let system = session.relation_detail("system", "queries").await.unwrap();
    assert!(!system.columns.is_empty());
    assert!(session.relation_detail("iox", "nope").await.is_err());

    // The sample of a measurement has its newest rows.
    let sample = session.sample("iox", "home", 2).await.unwrap();
    assert_eq!(rows(&sample.outcome).1.len(), 2);
    let sample = session.sample("system", "queries", 1).await.unwrap();
    assert!(matches!(sample.outcome, Outcome::Rows { .. }));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn a_large_result_stays_open_and_comes_in_pages() {
    let (_container, profile) = start_server(&["--without-auth"], &[]).await;
    seed(&profile, 30_000).await;
    let adapter = start_connector().await;
    let session = open(&adapter, &profile, None).await;

    let report = session
        .run(
            "SELECT usage, time FROM cpu ORDER BY time DESC",
            RunTarget::All,
            LIMITS,
        )
        .await;
    let result = report.open_result.expect("the result stays open");
    let mut fetched = rows(&report.statements[0].outcome).1.len();
    assert_eq!(fetched, 500);
    let next = session.fetch(result, 500).await.unwrap();
    assert_eq!(next.rows.len(), 500);
    assert!(!next.is_complete);
    assert_eq!(
        next.rows[0][0].as_deref(),
        Some("0.0"),
        "row 501 is point 500"
    );
    fetched += next.rows.len();
    let last = loop {
        let page = session.fetch(result, 10_000).await.unwrap();
        assert!(page.error.is_none(), "{:?}", page.error);
        fetched += page.rows.len();
        if page.is_complete {
            break page;
        }
    };

    assert_eq!(fetched, 30_000);
    assert_eq!(last.total_rows, Some(30_000));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn a_statement_stops_at_a_cancel_and_at_the_query_timeout() {
    let (_container, mut profile) = start_server(&["--without-auth"], &[]).await;
    seed(&profile, 30_000).await;
    let adapter = start_connector().await;
    // A join of each point with each point: 900 million rows.
    let slow = "SELECT count(*) FROM cpu a CROSS JOIN cpu b WHERE a.usage + b.usage > 1";

    let session = Arc::new(open(&adapter, &profile, None).await);
    let runner = Arc::clone(&session);
    let run = tokio::spawn(async move { runner.run(slow, RunTarget::All, LIMITS).await });
    tokio::time::sleep(Duration::from_millis(500)).await;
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
    // The session runs the next statement.
    let report = session.run("SELECT 1", RunTarget::All, LIMITS).await;
    assert_eq!(rows(&report.statements[0].outcome).1, [[text("1")]]);

    profile.query_timeout_secs = Some(1);
    let session = open(&adapter, &profile, None).await;
    let report = session.run(slow, RunTarget::All, LIMITS).await;
    match &report.statements[0].outcome {
        Outcome::Failed { error, .. } => assert_eq!(error.kind, QueryErrorKind::Timeout),
        other => panic!("{other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn the_plan_comes_in_the_common_form() {
    let (_container, profile) = start_server(&["--without-auth"], &[]).await;
    seed(&profile, 100).await;
    let adapter = start_connector().await;
    let session = open(&adapter, &profile, None).await;
    let statement = "SELECT room, avg(temp) FROM home GROUP BY room;";

    let estimate = session.read_plan(statement, false).await.unwrap();
    let measured = session.read_plan(statement, true).await.unwrap();

    assert_eq!(
        estimate.statement,
        "EXPLAIN SELECT room, avg(temp) FROM home GROUP BY room"
    );
    assert!(estimate.text.contains("logical_plan"));
    assert!(estimate.text.contains("physical_plan"));
    let common = estimate.plan.expect("a plan in the common form");
    assert!(!common.is_measured);
    assert!(
        common.root.operation.ends_with("Exec"),
        "{}",
        common.root.operation
    );
    assert_eq!(common.hints.len(), 1, "{:?}", common.hints);
    assert_eq!(common.hints[0].title, "No time range");

    assert!(measured.statement.starts_with("EXPLAIN ANALYZE SELECT"));
    assert!(measured.text.contains("Plan with Metrics"));
    let common = measured.plan.expect("a measured plan in the common form");
    assert!(common.is_measured);
    assert_eq!(common.root.actual_rows, Some(2.0));
    assert!(common.root.self_ms.is_some());

    let error = session
        .read_plan("SELECT * FROM nope", false)
        .await
        .unwrap_err();
    assert!(error.message.contains("nope"), "{}", error.message);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn a_read_only_connection_refuses_writes() {
    let (_container, mut profile) = start_server(&["--without-auth"], &[]).await;
    profile.database = INTERNAL_DATABASE.to_owned();
    profile.read_only = true;
    // `prefer` uses a plain connection for a server without TLS.
    profile.tls_mode = TlsMode::Prefer;
    let adapter = start_connector().await;
    let session = open(&adapter, &profile, None).await;
    // `require` and `verify-full` do not use a plain connection.
    for mode in [TlsMode::Require, TlsMode::VerifyFull] {
        let mut with_tls = profile.clone();
        with_tls.tls_mode = mode;
        let error = adapter
            .test_connection(&with_tls, None, Path::new("/"))
            .await
            .unwrap_err();
        assert_eq!(error.kind, ConnectErrorKind::Tls, "{mode:?} {error:?}");
    }

    let report = session
        .run("SELECT 1;\nDELETE FROM home", RunTarget::All, LIMITS)
        .await;

    assert!(matches!(report.statements[0].outcome, Outcome::Rows { .. }));
    match &report.statements[1].outcome {
        Outcome::Failed { error, .. } => assert!(error.message.contains("read-only")),
        other => panic!("{other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn a_server_that_stops_in_a_result_is_a_lost_connection() {
    let (container, profile) = start_server(&["--without-auth"], &[]).await;
    seed(&profile, 30_000).await;
    let adapter = start_connector().await;
    let session = open(&adapter, &profile, None).await;
    // 900 million rows. The server cannot send them before it stops.
    let report = session
        .run(
            "SELECT a.usage FROM cpu a CROSS JOIN cpu b",
            RunTarget::All,
            LIMITS,
        )
        .await;
    let result = report.open_result.expect("the result stays open");

    container.stop().await.expect("the container must stop");
    // The connector can have rows that the server sent before it stopped.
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

/// Makes the first admin token of a server.
async fn admin_token(container: &Server) -> String {
    let mut result = container
        .exec(ExecCommand::new([
            "influxdb3",
            "create",
            "token",
            "--admin",
        ]))
        .await
        .expect("the token command must run");
    let output = String::from_utf8(result.stdout_to_vec().await.unwrap()).unwrap();
    let start = output.find("apiv3_").expect("the output must have a token");
    output[start..]
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn the_server_checks_the_token_and_the_database() {
    let (container, mut profile) = start_server(&[], &[]).await;
    profile.database = INTERNAL_DATABASE.to_owned();
    let token = Secret::new(admin_token(&container).await);
    let adapter = start_connector().await;
    let test = |profile: ConnectionProfile, token: Option<Secret>| {
        let adapter = &adapter;
        async move {
            adapter
                .test_connection(&profile, token.as_ref(), Path::new("/"))
                .await
        }
    };

    let missing = test(profile.clone(), None).await.unwrap_err();
    let wrong = test(profile.clone(), Some(Secret::new("apiv3_wrong-token")))
        .await
        .unwrap_err();
    let right = test(profile.clone(), Some(token.clone())).await;
    profile.database = "nodb".to_owned();
    let no_database = test(profile, Some(token.clone())).await.unwrap_err();

    assert_eq!(
        missing.kind,
        ConnectErrorKind::Authentication,
        "{missing:?}"
    );
    assert_eq!(wrong.kind, ConnectErrorKind::Authentication, "{wrong:?}");
    assert!(wrong.detail.contains("Check the token"), "{}", wrong.detail);
    assert!(
        !wrong.detail.contains("apiv3_wrong-token"),
        "the detail must not contain the token"
    );
    let info = right.expect("the token of the server must connect");
    assert!(info.version.starts_with("Core 3."), "{}", info.version);
    assert_eq!(
        no_database.kind,
        ConnectErrorKind::DatabaseNotFound,
        "{no_database:?}"
    );
    assert!(!no_database.detail.contains(token.expose()));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn the_tls_mode_selects_encryption_and_the_certificate_check() {
    let certificate = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let (_container, mut profile) = start_server(
        &[
            "--without-auth",
            "--tls-cert",
            "/tls/cert.pem",
            "--tls-key",
            "/tls/key.pem",
        ],
        &[
            ("/tls/cert.pem", certificate.cert.pem().into_bytes()),
            (
                "/tls/key.pem",
                certificate.signing_key.serialize_pem().into_bytes(),
            ),
        ],
    )
    .await;
    profile.database = INTERNAL_DATABASE.to_owned();
    let adapter = start_connector().await;
    let test = |mode: TlsMode| {
        let mut profile = profile.clone();
        profile.tls_mode = mode;
        let adapter = &adapter;
        async move {
            adapter
                .test_connection(&profile, None, Path::new("/"))
                .await
        }
    };

    let require = test(TlsMode::Require).await;
    let prefer = test(TlsMode::Prefer).await;
    let verify = test(TlsMode::VerifyFull).await.unwrap_err();
    let disable = test(TlsMode::Disable).await;

    let info = require.expect("`require` accepts a certificate that the computer does not trust");
    assert!(info.version.starts_with("Core 3."), "{}", info.version);
    prefer.expect("`prefer` uses TLS when the server has it");
    assert_eq!(verify.kind, ConnectErrorKind::Tls, "{verify:?}");
    assert!(
        disable.is_err(),
        "a server with TLS refuses a plain connection"
    );

    // A session with TLS runs statements.
    let mut with_tls = profile.clone();
    with_tls.tls_mode = TlsMode::Require;
    let session = open(&adapter, &with_tls, None).await;
    let report = session.run("SELECT 2", RunTarget::All, LIMITS).await;
    assert_eq!(rows(&report.statements[0].outcome).1, [[text("2")]]);
}

fn set(column: u32, value: &str) -> CellChange {
    CellChange {
        column,
        value: Some(value.to_owned()),
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn new_rows_are_written_in_one_request() {
    let (_container, profile) = start_server(&["--without-auth"], &[]).await;
    seed(&profile, 0).await;
    let adapter = start_connector().await;
    let session = open(&adapter, &profile, None).await;
    let statement = "SELECT time, room, temp, co, ok, note FROM home ORDER BY time DESC";
    let report = session.run(statement, RunTarget::All, LIMITS).await;
    let (columns, _) = rows(&report.statements[0].outcome);
    let target = match session.check_edit(statement, &columns).await {
        EditCheck::Editable { target } => target,
        EditCheck::ReadOnly { reason } => panic!("{reason}"),
    };
    assert!(target.can_insert && !target.can_update && !target.can_delete);

    let changes = vec![
        RowChange::Insert {
            cells: vec![set(1, "Hall"), set(2, "19"), set(3, "2"), set(5, "new")],
        },
        RowChange::Insert {
            cells: vec![
                set(0, "2026-01-02T03:04:05Z"),
                set(1, "Hall"),
                set(2, "18.5"),
                set(4, "false"),
            ],
        },
    ];
    let shown = session.edit_statements(&target, &changes).await.unwrap();
    assert_eq!(shown[0], "home,room=Hall temp=19.0,co=2i,note=\"new\"");
    assert_eq!(
        shown[1],
        "home,room=Hall temp=18.5,ok=false 1767323045000000000"
    );
    let outcome = session.apply_edits(&target, &changes).await;
    let EditOutcome::Committed { rows: added } = outcome else {
        panic!("{outcome:?}");
    };
    let second = added[1].as_ref().unwrap();
    assert!(
        second[0]
            .as_deref()
            .unwrap()
            .starts_with("2026-01-02T03:04:05"),
        "{second:?}"
    );
    assert_eq!(
        second[1..5],
        [text("Hall"), text("18.5"), None, text("false")]
    );
    assert_eq!(
        added[0].as_ref().unwrap()[1..4],
        [text("Hall"), text("19.0"), text("2")]
    );

    // A value of a wrong type stops the commit before the write. No row is added.
    let wrong = vec![
        RowChange::Insert {
            cells: vec![set(2, "1")],
        },
        RowChange::Insert {
            cells: vec![set(3, "many")],
        },
    ];
    match session.apply_edits(&target, &wrong).await {
        EditOutcome::Failed { change, error, .. } => {
            assert_eq!(change, Some(1));
            assert!(error.message.contains("co:"), "{error:?}");
        }
        other => panic!("{other:?}"),
    }
    let report = session
        .run(
            "SELECT count(*) FROM home WHERE room = 'Hall'",
            RunTarget::All,
            LIMITS,
        )
        .await;
    assert_eq!(rows(&report.statements[0].outcome).1, [[text("2")]]);

    // The server refuses a value of a different type than the field has. The
    // position of the line gives the change.
    let mut stale = target.clone();
    stale.detail = stale.detail.replace("integer", "string");
    let refused = vec![
        RowChange::Insert {
            cells: vec![set(2, "1")],
        },
        RowChange::Insert {
            cells: vec![set(3, "two")],
        },
    ];
    match session.apply_edits(&stale, &refused).await {
        EditOutcome::Failed { change, error, .. } => {
            assert!(error.message.contains("No row is added"), "{error:?}");
            assert_eq!(change, Some(1), "{error:?}");
        }
        other => panic!("{other:?}"),
    }
    let report = session
        .run(
            "SELECT count(*) FROM home WHERE room IS NULL",
            RunTarget::All,
            LIMITS,
        )
        .await;
    assert_eq!(rows(&report.statements[0].outcome).1, [[text("0")]]);

    let grouped = "SELECT room, avg(temp) FROM home GROUP BY room";
    let check = session
        .check_edit(grouped, &["room".to_owned(), "avg(home.temp)".to_owned()])
        .await;
    assert!(matches!(check, EditCheck::ReadOnly { .. }));
}

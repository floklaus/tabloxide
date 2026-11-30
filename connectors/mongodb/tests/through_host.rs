//! Runs the connector program through the connector host against MongoDB in a
//! Docker container. These tests need Docker, as the PostgreSQL tests do:
//! `cargo test -p tabloxide-connector-mongodb -- --ignored`

use std::path::Path;
use std::sync::Arc;
use tabloxide_connector_host::{ConnectorProcess, EngineRegistry, MANIFEST_FILE, RemoteAdapter};
use tabloxide_core::{
    CellChange, ConnectErrorKind, ConnectionProfile, DbAdapter, EditCheck, EditOutcome, EditTarget,
    Engine, Outcome, QueryErrorKind, QueryLanguage, QuerySession, RowChange, RunLimits, RunTarget,
    Secret, TlsMode,
};
use testcontainers_modules::mongo::Mongo;
use testcontainers_modules::testcontainers::runners::AsyncRunner;
use testcontainers_modules::testcontainers::{ContainerAsync, ImageExt};

const MONGO_TAG: &str = "8.0";
const LIMITS: RunLimits = RunLimits {
    page_rows: 500,
    buffered_rows: 1000,
};

async fn start_server(env: &[(&str, &str)]) -> (ContainerAsync<Mongo>, ConnectionProfile) {
    let mut image = Mongo::default().with_tag(MONGO_TAG);
    for (key, value) in env {
        image = image.with_env_var(*key, *value);
    }
    let container = image
        .start()
        .await
        .expect("the MongoDB container must start");
    let mut profile = ConnectionProfile::template();
    profile.engine = Engine::new("mongodb");
    profile.host = container.get_host().await.unwrap().to_string();
    profile.port = container.get_host_port_ipv4(27017).await.unwrap();
    profile.database = "app".to_owned();
    profile.tls_mode = TlsMode::Disable;
    profile.connect_timeout_secs = 10;
    (container, profile)
}

async fn start_connector() -> RemoteAdapter {
    let program = Path::new(env!("CARGO_BIN_EXE_tabloxide-connector-mongodb"));
    let process = ConnectorProcess::start(program, &[], &[], "mongodb")
        .await
        .expect("the connector must start");
    RemoteAdapter::new(Arc::new(process))
}

/// The manifest does not tell if a connector gives execution plans. Thus the engine
/// list has this data only after the connector started. This test needs no Docker.
#[tokio::test(flavor = "multi_thread")]
async fn the_engine_list_has_the_capabilities_of_a_connector_that_runs() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("dev").join("mongodb");
    std::fs::create_dir_all(&folder).unwrap();
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join(MANIFEST_FILE);
    std::fs::copy(manifest, folder.join(MANIFEST_FILE)).unwrap();
    let program = Path::new(env!("CARGO_BIN_EXE_tabloxide-connector-mongodb"));
    std::fs::copy(program, folder.join(program.file_name().unwrap())).unwrap();
    let registry = EngineRegistry::new(
        Vec::new(),
        root.path().join("installed"),
        Some(root.path().join("dev")),
    );
    let capabilities = |registry: &EngineRegistry| {
        let entry = registry
            .list()
            .into_iter()
            .find(|entry| entry.info.engine.as_str() == "mongodb")
            .expect("the list must have the connector");
        entry.info.capabilities
    };

    // Before the start, the list has only the data of the manifest.
    assert!(!capabilities(&registry).explain_plan);

    registry
        .adapter(&Engine::new("mongodb"))
        .await
        .expect("the connector must start");

    assert!(capabilities(&registry).explain_plan);
    assert!(capabilities(&registry).measured_plan);
}

async fn open(
    adapter: &RemoteAdapter,
    profile: &ConnectionProfile,
    password: Option<&Secret>,
) -> QuerySession {
    let session = adapter
        .connect(profile, password, Path::new("/"))
        .await
        .expect("the session must open");
    QuerySession::new(session, QueryLanguage::MongodbShell)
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

fn affected(outcome: &Outcome) -> u64 {
    match outcome {
        Outcome::Command { affected_rows } => *affected_rows,
        other => panic!("not a command: {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn statements_results_and_the_catalog_through_the_connector() {
    let (_container, profile) = start_server(&[]).await;
    let adapter = start_connector().await;
    let session = open(&adapter, &profile, None).await;
    assert!(session.server_info().version.starts_with("8."));

    // Writes.
    let script = "db.users.insertMany([{ _id: 1, name: 'Ann', age: 31 }, { _id: 2, name: 'Bob', tags: ['x'] }])\n\
                  db.users.updateOne({ _id: 2 }, { $set: { age: 40 } })\n\
                  db.users.createIndex({ name: 1 }, { unique: true })";
    let report = session.run(script, RunTarget::All, LIMITS).await;
    assert_eq!(report.statements.len(), 3, "{report:?}");
    assert_eq!(affected(&report.statements[0].outcome), 2);
    assert_eq!(affected(&report.statements[1].outcome), 1);

    // A find with a chain: the columns come from the documents, `_id` first.
    let report = session
        .run(
            "db.users.find({ age: { $gt: 30 } }).sort({ name: -1 })",
            RunTarget::All,
            LIMITS,
        )
        .await;
    let (columns, found) = rows(&report.statements[0].outcome);
    // `$set` adds `age` to the end of the document of Bob, which is first.
    assert_eq!(columns, ["_id", "name", "tags", "age"]);
    assert_eq!(
        found[0],
        vec![
            Some("2".into()),
            Some("Bob".into()),
            Some("[\"x\"]".into()),
            Some("40".into())
        ]
    );
    assert_eq!(found[1][2], None);

    // A count and a distinct.
    let report = session
        .run("db.users.countDocuments({})", RunTarget::All, LIMITS)
        .await;
    assert_eq!(
        rows(&report.statements[0].outcome).1,
        vec![vec![Some("2".to_owned())]]
    );
    let report = session
        .run("db.users.distinct('name')", RunTarget::All, LIMITS)
        .await;
    assert_eq!(rows(&report.statements[0].outcome).1.len(), 2);

    // A write error of the server is a failure with its code.
    let report = session
        .run(
            "db.users.insertOne({ _id: 3, name: 'Ann' })",
            RunTarget::All,
            LIMITS,
        )
        .await;
    match &report.statements[0].outcome {
        Outcome::Failed { error, .. } => {
            assert_eq!(error.kind, QueryErrorKind::Database);
            assert!(error.message.contains("duplicate key"), "{}", error.message);
        }
        other => panic!("{other:?}"),
    }

    // A syntax error has its position in the script.
    let report = session
        .run("db.users.find({ a: b })", RunTarget::All, LIMITS)
        .await;
    match &report.statements[0].outcome {
        Outcome::Failed { error, location } => {
            assert_eq!(error.position, Some(20));
            assert!(location.is_some());
        }
        other => panic!("{other:?}"),
    }

    // `use` changes the database of the next statements.
    let report = session
        .run(
            "use other\ndb.things.insertOne({ a: 1 })\nshow collections",
            RunTarget::All,
            LIMITS,
        )
        .await;
    assert_eq!(
        rows(&report.statements[2].outcome).1[0][0].as_deref(),
        Some("things")
    );

    // The catalog.
    let schemas = session.schemas().await.unwrap();
    let names: Vec<&str> = schemas.iter().map(|schema| schema.name.as_str()).collect();
    assert!(
        names.contains(&"app") && names.contains(&"other"),
        "{names:?}"
    );
    assert!(
        schemas
            .iter()
            .find(|schema| schema.name == "admin")
            .unwrap()
            .is_system
    );
    let relations = session.relations("app").await.unwrap();
    assert_eq!(relations[0].name, "users");
    let detail = session.relation_detail("app", "users").await.unwrap();
    assert_eq!(detail.columns[0].name, "_id");
    assert!(
        detail
            .indexes
            .iter()
            .any(|index| index.name == "name_1" && index.is_unique)
    );
    let sample = session.sample("app", "users", 1).await.unwrap();
    assert_eq!(rows(&sample.outcome).1.len(), 1);

    // The plan comes in the common form through the protocol.
    let plan = session
        .read_plan("db.users.find({ name: 'Ann' }).sort({ age: -1 })", true)
        .await
        .unwrap();
    let common = plan.plan.expect("a plan in the common form");
    assert!(common.is_measured);
    assert!(plan.text.contains("executionStats"));
    assert!(!common.root.operation.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn a_large_result_stays_open_and_comes_in_pages() {
    let (_container, profile) = start_server(&[]).await;
    let adapter = start_connector().await;
    let session = open(&adapter, &profile, None).await;
    let insert = "db.big.insertMany([".to_owned()
        + &(1..=1200)
            .map(|n| format!("{{ _id: {n} }}"))
            .collect::<Vec<_>>()
            .join(",")
        + "])";
    session.run(&insert, RunTarget::All, LIMITS).await;

    let report = session
        .run("db.big.find().sort({ _id: 1 })", RunTarget::All, LIMITS)
        .await;
    let result = report.open_result.expect("the result stays open");
    let next = session.fetch(result, 500).await.unwrap();
    let last = session.fetch(result, 500).await.unwrap();

    assert_eq!(rows(&report.statements[0].outcome).1.len(), 500);
    assert_eq!(next.rows[0][0].as_deref(), Some("501"));
    assert!(last.is_complete);
    assert_eq!(last.total_rows, Some(1200));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn a_read_only_connection_refuses_writes() {
    let (_container, mut profile) = start_server(&[]).await;
    profile.read_only = true;
    let adapter = start_connector().await;
    let session = open(&adapter, &profile, None).await;

    let report = session
        .run(
            "db.a.find()\ndb.a.insertOne({ x: 1 })",
            RunTarget::All,
            LIMITS,
        )
        .await;

    assert!(matches!(report.statements[0].outcome, Outcome::Rows { .. }));
    match &report.statements[1].outcome {
        Outcome::Failed { error, .. } => assert!(error.message.contains("read-only")),
        other => panic!("{other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn the_server_checks_the_user_and_the_password() {
    let (_container, mut profile) = start_server(&[
        ("MONGO_INITDB_ROOT_USERNAME", "root"),
        ("MONGO_INITDB_ROOT_PASSWORD", "s3cret"),
    ])
    .await;
    profile.user = "root".to_owned();
    profile
        .params
        .insert("authSource".to_owned(), "admin".to_owned());
    let adapter = start_connector().await;

    let wrong = adapter
        .test_connection(&profile, Some(&Secret::new("wrong")), Path::new("/"))
        .await
        .unwrap_err();
    let right = adapter
        .test_connection(&profile, Some(&Secret::new("s3cret")), Path::new("/"))
        .await;

    assert_eq!(wrong.kind, ConnectErrorKind::Authentication, "{wrong:?}");
    assert!(
        !wrong.detail.contains("wrong"),
        "the detail must not contain the password"
    );
    assert!(right.is_ok(), "{right:?}");
}

async fn start_replica_set() -> (ContainerAsync<Mongo>, ConnectionProfile) {
    use testcontainers_modules::testcontainers::core::ExecCommand;
    let container = Mongo::default()
        .with_tag(MONGO_TAG)
        .with_cmd(["--replSet", "rs0", "--bind_ip_all"])
        .start()
        .await
        .expect("the MongoDB container must start");
    let shell = |script: &str| {
        ExecCommand::new(["mongosh", "--quiet", "--eval", script].map(str::to_owned))
    };
    container
        .exec(shell(
            "rs.initiate({ _id: 'rs0', members: [{ _id: 0, host: 'localhost:27017' }] })",
        ))
        .await
        .expect("the replica set must start");
    // The node needs a moment to become the primary.
    let mut is_primary = false;
    for _ in 0..60 {
        let mut answer = container
            .exec(shell("db.hello().isWritablePrimary"))
            .await
            .expect("the shell must run");
        let output = answer.stdout_to_vec().await.unwrap_or_default();
        if String::from_utf8_lossy(&output).trim() == "true" {
            is_primary = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    assert!(is_primary, "the node must become the primary");
    let mut profile = ConnectionProfile::template();
    profile.engine = Engine::new("mongodb");
    profile.host = container.get_host().await.unwrap().to_string();
    profile.port = container.get_host_port_ipv4(27017).await.unwrap();
    profile.database = "app".to_owned();
    profile.tls_mode = TlsMode::Disable;
    profile.connect_timeout_secs = 10;
    // The member of the set has a host name for the inside of the container.
    profile
        .params
        .insert("directConnection".to_owned(), "true".to_owned());
    (container, profile)
}

const SEED: &str = "db.orders.insertMany([\
    { _id: 1, customer: 'Ann', total: 10, paid: false }, \
    { _id: 2, customer: 'Bob', total: 20.5, paid: true }, \
    { _id: '3', customer: 'Cy', total: 30, paid: false }])";

async fn edit_target(session: &QuerySession) -> EditTarget {
    let statement = "db.orders.find().sort({ customer: 1 })";
    let report = session.run(statement, RunTarget::All, LIMITS).await;
    let (columns, _) = rows(&report.statements[0].outcome);
    match session.check_edit(statement, &columns).await {
        EditCheck::Editable { target } => target,
        EditCheck::ReadOnly { reason } => panic!("{reason}"),
    }
}

fn cell(column: u32, value: &str) -> CellChange {
    CellChange {
        column,
        value: Some(value.to_owned()),
    }
}

async fn types_of(session: &QuerySession, id: &str) -> String {
    let statement = format!(
        "db.orders.aggregate([{{ $match: {{ _id: {id} }} }}, {{ $project: {{ _id: 0, t: {{ $type: '$total' }}, p: {{ $type: '$paid' }} }} }}])"
    );
    let report = session.run(&statement, RunTarget::All, LIMITS).await;
    let (_, values) = rows(&report.statements[0].outcome);
    values[0]
        .iter()
        .map(|value| value.clone().unwrap_or_default())
        .collect::<Vec<_>>()
        .join(",")
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn documents_change_in_the_grid_on_a_single_server() {
    let (_container, profile) = start_server(&[]).await;
    let adapter = start_connector().await;
    let session = open(&adapter, &profile, None).await;
    session.run(SEED, RunTarget::All, LIMITS).await;
    let target = edit_target(&session).await;
    // Columns: _id, customer, total, paid. `_id` cannot change.
    assert!(!target.is_atomic);
    assert_eq!(target.read_only, [0]);

    // A changed field keeps its type: the int total stays an int, the bool stays a bool.
    let changes = [
        RowChange::Update {
            key: vec!["1".to_owned()],
            cells: vec![cell(2, "12"), cell(3, "true")],
        },
        RowChange::Delete {
            key: vec!["3".to_owned()],
        },
        RowChange::Insert {
            cells: vec![cell(1, "Dee"), cell(2, "7.5")],
        },
    ];
    let outcome = session.apply_edits(&target, &changes).await;
    let EditOutcome::Committed { rows: changed } = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(
        changed[0].as_ref().unwrap()[1..],
        [
            Some("Ann".to_owned()),
            Some("12".to_owned()),
            Some("true".to_owned())
        ]
    );
    assert_eq!(changed[1], None);
    assert!(
        changed[2].as_ref().unwrap()[0]
            .as_deref()
            .unwrap()
            .starts_with("ObjectId(\"")
    );
    assert_eq!(types_of(&session, "1").await, "int,bool");
    let report = session
        .run(
            "db.orders.countDocuments({ _id: '3' })",
            RunTarget::All,
            LIMITS,
        )
        .await;
    assert_eq!(
        rows(&report.statements[0].outcome).1,
        [vec![Some("0".to_owned())]]
    );

    // Without a transaction, the change before a failure stays.
    let failing = [
        RowChange::Update {
            key: vec!["2".to_owned()],
            cells: vec![cell(1, "Robert")],
        },
        RowChange::Update {
            key: vec!["99".to_owned()],
            cells: vec![cell(1, "Ghost")],
        },
    ];
    let outcome = session.apply_edits(&target, &failing).await;
    let EditOutcome::Failed {
        change, committed, ..
    } = outcome
    else {
        panic!("{outcome:?}");
    };
    assert_eq!(change, Some(1));
    assert_eq!(committed.len(), 1);
    let report = session
        .run(
            "db.orders.find({ _id: 2 }, { customer: 1 })",
            RunTarget::All,
            LIMITS,
        )
        .await;
    assert_eq!(
        rows(&report.statements[0].outcome).1[0][1],
        Some("Robert".to_owned())
    );

    // A value that does not fit the type of its field fails.
    let wrong = [RowChange::Update {
        key: vec!["1".to_owned()],
        cells: vec![cell(2, "many")],
    }];
    let outcome = session.apply_edits(&target, &wrong).await;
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
async fn a_replica_set_commits_the_changes_in_one_transaction() {
    let (_container, profile) = start_replica_set().await;
    let adapter = start_connector().await;
    let session = open(&adapter, &profile, None).await;
    session.run(SEED, RunTarget::All, LIMITS).await;
    let target = edit_target(&session).await;
    assert!(target.is_atomic);

    let failing = [
        RowChange::Delete {
            key: vec!["1".to_owned()],
        },
        RowChange::Update {
            key: vec!["99".to_owned()],
            cells: vec![cell(1, "Ghost")],
        },
    ];
    let outcome = session.apply_edits(&target, &failing).await;

    let EditOutcome::Failed {
        change, committed, ..
    } = outcome
    else {
        panic!("{outcome:?}");
    };
    assert_eq!(change, Some(1));
    assert!(committed.is_empty());
    let report = session
        .run("db.orders.countDocuments({})", RunTarget::All, LIMITS)
        .await;
    assert_eq!(
        rows(&report.statements[0].outcome).1,
        [vec![Some("3".to_owned())]]
    );
}

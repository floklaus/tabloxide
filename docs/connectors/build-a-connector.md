---
title: Build a connector
description: Connect Tabloxide to a new database engine with a separate program.
protocol: v1
---

A connector is a separate program that connects Tabloxide to one database engine. Tabloxide starts the program, talks to it with gRPC on the loopback address, and stops it. You can write a connector in any programming language. Tabloxide does not need a change for a new connector.

This guide is for people who build a connector. It has these parts:

1. What a connector does
2. The contract
3. The start and stop rules
4. A connector in Rust
5. A connector in a different language
6. Test the connector on your computer
7. Make a package
8. Publish and trust

## 1. What a connector does

A connector does the work of one database driver. It opens connections, runs statements, sends the rows in pages, and reads the catalog: the schemas, the tables, the columns, and the indexes.

Tabloxide keeps these functions. A connector cannot go around them:

- The confirmation before a destructive statement.
- The query history, and the rule that a statement with a password does not go into the history.
- The password store.
- The AI assistant.

A connector gets only the statements that Tabloxide released.

## 2. The contract

The file [`connector.proto`](https://tabloxide.org/connectors/v1/connector.proto) is the contract. It is version 1 of the protocol, with the package name `tabloxide.connector.v1`. Generate the code of your language from this file.

| Operation | What the connector does |
| --- | --- |
| `Describe` | Tells the engine name, the display name, its own version, the query language, the default port, and the capabilities. It needs no database. |
| `TestConnection` | Connects, reads the server version, and disconnects. |
| `OpenSession`, `CloseSession` | Opens and closes a session. A session runs one statement at a time. |
| `Execute` | Runs one statement. The answer is a stream: first the columns, then pages of rows. The last page has `end`. |
| `Cancel` | Stops the active statement of a session. |
| `ListSchemas`, `ListRelations`, `DescribeRelation` | The catalog. |
| `SampleStatement` | The statement that reads the first rows of a table, with the quotes of the engine. |
| `ReadPlan` | Gives the execution plan of one statement: as text, and since minor version 3 also in the common form `Plan`. With `run`, the engine runs the statement to measure it. Since minor version 2. A connector without plans answers with the status `UNIMPLEMENTED`, and sets the capability `explain_plan` to false. |

Obey these rules:

- **Read rows only on request.** The stream of `Execute` stops while Tabloxide does not read. Do not read all rows into memory.
- **A failed statement is a normal answer.** Send an `ExecuteEvent` with `error`: the kind, the message, and the position. Use a gRPC error status only for a defect of the connector.
- **Keep the password secret.** The password comes in `TestConnection` and `OpenSession`. Do not write it to a log, to a file, or into an error message.
- **Read-only connections.** When `read_only` is true, refuse each statement that changes data or the structure.

### The AI assistant and your connector

The assistant of Tabloxide uses the data of your connector. Your connector never talks to the AI service, and it never sees an answer.

- **The catalog is the structure that the AI gets.** The assistant reads `ListSchemas`, `ListRelations`, and `DescribeRelation`, and sends the names, the types, the indexes, and the constraints. Do not put values of rows into the catalog. A column has no default value in the text for the AI.
- **Columns from a sample.** If your engine has no fixed structure, you can make the columns from a sample of documents. Then set `columns_from_sample` in `RelationDetail` (since minor version 2). Give the names and the types of the fields only, never a value. Tabloxide tells the AI and the user that the list can be incomplete.
- **The plan.** If the capability `explain_plan` is true, the assistant asks `ReadPlan` for its plan analysis. The assistant uses the `text` of the answer. See "The execution plan" below.
- **The language guide.** The assistant has a guide for `sql`, `sql-mysql`, `sql-tsql`, `sql-oracle`, `mongodb-shell`, and `cypher`. For a different language it uses a general guide, and the user sees that the answers can be less exact. A connector cannot send its own guide, because Tabloxide does not send text of a connector to the AI service as instructions.

### The execution plan

The Plan tab of Tabloxide shows the plan of the statement at the cursor. The user selects **Explain** or **Explain and measure**. Tabloxide then calls `ReadPlan`.

- **Capabilities.** Set `explain_plan` if your engine gives plans. Set `measured_plan` (since minor version 3) if your engine can run the statement to measure its plan. For a connector of minor version 2, Tabloxide uses the value of `explain_plan` for both.
- **The statement.** The statement has no `EXPLAIN`. Your connector adds what the engine needs.
- **`run`.** Tabloxide sends `run` only for a statement that its check of the language marks as a read. For a language that Tabloxide does not know, `run` is never true. The user confirms each measured plan first.
- **`text`.** Give the plan as the engine gives it, for example JSON. Tabloxide shows it in the "Original" view, and the assistant reads it.
- **`plan`** (since minor version 3). Give the plan also in the common form, so that the Plan tab can show the steps. Without it, the tab shows only the original text.

The common form has these rules:

- `root` is the last step, the step that gives the result. `children` are the steps that give their rows to a step.
- `self_cost` and `self_ms` are for the step alone, without its child steps. Tabloxide adds them for the totals and marks the three largest steps.
- `estimated_rows` and `actual_rows` are for one run of the step. Tabloxide marks a step if the two values differ by a factor of 10 or more.
- `explanation` is one or two sentences about the operation, for a person who does not know your engine.
- A field has the name of your engine, for example `keysExamined`. Add an `explanation` if the name is not clear.
- A hint names its step with a path: `0` is the root, `0.1` is the second child of the root. Give a hint only for a probable cause of a slow statement, with what to do.

### Query languages

`Describe` tells the query language of the engine. Tabloxide reads the statements of these languages for its checks:

| Language | Engines | Special rules |
| --- | --- | --- |
| `sql` | PostgreSQL, DuckDB, InfluxDB 3 | Dollar quotes and `E''` strings. |
| `sql-mysql` | MySQL, MariaDB | Backticks, `#` comments, backslash escapes, and `DELIMITER` lines. |
| `sql-tsql` | SQL Server | `[ ]` names. A batch with `DECLARE`, `IF`, `WHILE`, or `BEGIN ... END`, and a routine definition, run up to a `GO` line. |
| `sql-oracle` | Oracle Database | `q'[ ]'` strings. A PL/SQL block or unit runs up to a `/` line. |
| `mongodb-shell` | MongoDB | The subset of section 10.2 of `Connector Design.md`. |
| `cypher` | Neo4j | Cypher. |

For a different language, Tabloxide asks the user before each run, and it does not write the statements into the history.

### Graph values

A graph engine can send nodes, relationships, and paths. Tabloxide then shows the result in its graph view. Give the column the type `NODE`, `RELATIONSHIP`, or `PATH`, and write each value as JSON in this form:

| Type | JSON |
| --- | --- |
| `NODE` | `{"id": "n1", "labels": ["Person"], "properties": {"name": "Ann"}}` |
| `RELATIONSHIP` | `{"id": "r1", "type": "KNOWS", "start": "n1", "end": "n2", "properties": {}}` |
| `PATH` | `{"nodes": [node, …], "relationships": [relationship, …]}` |

The objects must have exactly these keys. `id`, `start`, and `end` are text. A list of nodes in a cell of a different type also shows in the graph.

## 3. The start and stop rules

1. Tabloxide starts the program with a random token in the environment variable `TABLOXIDE_CONNECTOR_TOKEN`.
2. The connector listens on `127.0.0.1`, on a port that the operating system selects.
3. The connector writes one line to standard output: `TABLOXIDE_CONNECTOR_PORT=<port>`.
4. Each request has the header `authorization: Bearer <token>`. Refuse each request without the correct token.
5. The connector stops when its standard input closes. Thus it does not stay after Tabloxide stops.

Write logs to standard error, not to standard output.

## 4. A connector in Rust

The crate `tabloxide-connector-sdk` does steps 2 to 5 for you. Implement the traits `DbAdapter` and `Session` of the crate `tabloxide-core`, then serve your adapter:

```rust
use std::sync::Arc;

#[tokio::main]
async fn main() -> Result<(), tabloxide_connector_sdk::ServeError> {
    let adapter = Arc::new(MyAdapter::default());
    tabloxide_connector_sdk::serve(adapter, env!("CARGO_PKG_VERSION")).await
}
```

The Tabloxide repository has three complete examples. The MongoDB connector in `connectors/mongodb` has a query language of its own. The InfluxDB 3 connector in `connectors/influxdb` uses SQL and reads its rows as a stream. The Neo4j connector in `connectors/neo4j` speaks a binary protocol and sends graph values.

## 5. A connector in a different language

Generate the server code from `connector.proto` with the gRPC tools of your language. For example, in Go:

```sh
protoc --go_out=. --go-grpc_out=. tabloxide/connector/v1/connector.proto
```

Then do the steps of section 3 yourself. Compare the token in a time that does not depend on the first difference.

## 6. Test the connector on your computer

A development build of Tabloxide reads connectors from the folder in `TABLOXIDE_CONNECTOR_DIR`. Each connector is in a sub-folder with its `connector.toml` and its program:

```sh
TABLOXIDE_CONNECTOR_DIR="$PWD/my-connectors" pnpm dev
```

In the Tabloxide repository, `pnpm connectors:dev` builds the connectors of the repository into `target/connectors`. A release build ignores the variable.

## 7. Make a package

A package is a `.tar.gz` file with two files at its top level: `connector.toml` and the program.

```toml
engine = "redis"            # lower case letters, digits, and "-"
display_name = "Redis"
version = "0.1.0"           # semantic version
protocol = 1                # major version of the protocol
program = "tabloxide-connector-redis"   # ".exe" is added on Windows
language = "redis"          # the query language
default_port = 6379         # leave it out for a file database
publisher = "Example Labs"
```

```sh
tar -czf tabloxide-connector-redis-0.1.0-x86_64-unknown-linux-gnu.tar.gz \
  -C package connector.toml tabloxide-connector-redis
```

Make one package for each target. Tabloxide refuses a package with folders, with links, or with a program that is not in it.

## 8. Publish and trust

- **Official connectors** are in the signed list at `https://tabloxide.org/connectors/v1/index.json`. Tabloxide checks the signature of the list and the SHA-256 checksum of each file. An official connector installs without a question.
- **Other connectors** install from a file, in Preferences, Connectors, "Install from a file…".

> **Trust rule.** A connector without the signature of the Tabloxide project needs a confirmation. The dialog names the publisher, if the package gives one. It tells the user that the connector can read the passwords and the data of its connections. The confirmation is for one version of one connector.

A connector runs with the permissions of the user, without a sandbox. Thus give your users the source code and a checksum of each package.

To propose an official connector, open an issue in the Tabloxide repository.

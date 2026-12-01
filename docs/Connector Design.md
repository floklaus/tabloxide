# Connector design

A connector is a separate program that connects Tabloxide to one database engine. This document gives the design. It accompanies `Database Kinds Backlog.md`.

Status on 2026-11-16: the product owner made the decisions of section 2. Section 8 gives the stages and their status.

Status on 2026-11-25: the product owner decided that MongoDB is the first connector, and that the downloads come from tabloxide.org. Section 10 gives the design for MongoDB. It changes the sequence of the stages.

Status on 2026-11-28: the product owner decided that the InfluxDB connector supports InfluxDB 3 with SQL. Section 11 gives its design.

Status on 2026-11-28, later: the product owner asked for a Neo4j connector with the graph view in the same round. Section 12 gives its design.

Status on 2026-11-29: the product owner asked for changes of rows in the grid for MongoDB, Neo4j, and InfluxDB 3. Section 13 gives the design.

## 1. Why connectors

Each database engine needs a driver. A driver in the Tabloxide program makes the installer larger and the build longer for all users, also for the users who do not use that engine. DuckDB, for example, is a C++ library that the build compiles from source.

With connectors:

- The installer has the core and one engine. A user downloads only the connectors for the engines that the user has.
- A defect in a driver stops the connector, not Tabloxide.
- Other people can build a connector, in any programming language, without a change of Tabloxide.

## 2. Decisions

| Topic            | Decision                                                                                                                                                         |
| ---------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Protocol         | gRPC on a local socket.                                                                                                                                          |
| Built-in engines | PostgreSQL only. DuckDB and all new engines are connectors. Changed on 2026-11-25: DuckDB stays built in until the measurement of stage 3. |
| Delivery         | Tabloxide downloads a connector when the user selects its engine. An install from a local file is also possible.                                                 |
| Download place   | The signed index is at `https://tabloxide.org/connectors/v1/index.json`. The packages are assets of GitHub releases. The index has the full address of each package. |
| First connector  | MongoDB. DuckDB stays built in until the measurement of stage 3.                                                                                                  |
| Trust            | A connector with the signature of the Tabloxide project runs without a question. A connector from a different source needs a confirmation that names the risk.   |

## 3. Parts

```text
Tabloxide (core)                                   Connector (one for each engine)
+---------------------------------------------+    +--------------------------------+
| UI                                          |    | gRPC server                    |
| Commands, guardrails, history, assistant    |    | Driver of the database engine  |
| Connector host:                             |    +---------------+----------------+
|   - finds, downloads, and checks connectors |                    |
|   - starts and stops connector processes    |  gRPC, loopback    |  protocol of the engine
|   - gRPC client that implements DbAdapter   +--------------------+----------> database
| Built-in adapter: PostgreSQL                |
+---------------------------------------------+
```

- The **connector host** is new code in the core. For the other parts of the core, a connector is a `DbAdapter` and a `Session`, the same as the PostgreSQL adapter.
- The **guardrails, the query history, the password check, and the assistant stay in the core.** A connector cannot go around them. A connector only gets statements that the core released.
- One connector process serves all sessions of its engine. Thus a file engine such as DuckDB can keep one instance of a database file, as the adapter does now.

## 4. Protocol

The file `crates/connector-protocol/proto/tabloxide/connector/v1/connector.proto` is the contract. A connector in any language generates its code from that file.

### Transport

- The connector listens on the loopback address `127.0.0.1` with a port that the operating system selects. Tabloxide passes no port.
- Tabloxide starts the connector with a random token in the environment variable `TABLOXIDE_CONNECTOR_TOKEN`. The connector writes one line with its port to standard output. Each request has the token in the header `authorization`. A connector refuses a request without the correct token.
- The loopback address is the same on Linux, macOS, and Windows. A Unix socket or a named pipe would need different code for each platform. The token prevents that a different program of the same machine uses the connector.
- The connector stops when its standard input closes. Thus a connector does not stay after Tabloxide stopped.

### Operations

The operations are the methods of the `DbAdapter` and `Session` traits of `crates/core/src/adapter.rs`.

| Operation                                | Function                                                                                          |
| ---------------------------------------- | ------------------------------------------------------------------------------------------------- |
| `Describe`                               | The engine name, the protocol version, the capabilities, and the fields of a connection profile.  |
| `TestConnection`                         | Connects, reads the server version, and disconnects.                                              |
| `OpenSession`, `CloseSession`            | Opens and closes a session. A session runs one statement at a time.                               |
| `Execute`                                | Starts one statement. The answer is a stream: the columns, then pages of rows, then the end.      |
| `Cancel`                                 | Cancels the active statement of a session.                                                        |
| `ListSchemas`, `ListRelations`, `DescribeRelation` | The catalog. A later version replaces these with the catalog tree of backlog item F9.   |
| `SampleStatement`                        | The statement that reads the first rows of a table, with the quotes of the engine.                |
| `ReadPlan`                               | The execution plan of one statement. Since minor version 2.                                       |
| `CheckEdit`, `EditStatements`, `ApplyEdits` | The changes of rows in the grid: the check of a result, the statements for the user, and the commit. Since minor version 4. |

### Rules

- **Flow control.** Tabloxide reads a page only when the grid needs it. The stream of gRPC stops the connector until Tabloxide reads. A connector must not read all rows into memory.
- **Versions.** The package name has the major version (`v1`). A new field is a minor change. `Describe` tells the versions that a connector supports, and Tabloxide refuses a connector that it cannot talk to, with a message for the user.
- **Errors.** A failed statement is a normal answer with the kind, the message, and the position, as `QueryError` has now. A gRPC error status is for a defect of the connector or of the transport.
- **Secrets.** The password goes to the connector in the `OpenSession` request and in no other place. A connector must not write it to a log or to a file.

## 5. Delivery

- An **index file** lists the official connectors: the engine, the version, the protocol version, and, for each platform, the download address, the size, and the SHA-256 checksum. The index file has a signature.
- When the user selects an engine without a connector, Tabloxide shows the name, the size, and the source, and asks before the download. Tabloxide makes no network request for connectors without this question.
- Tabloxide checks the checksum and the signature before it keeps the file. The files are in the application data folder, in `connectors/<engine>/<version>/`.
- **Install from a file:** the user selects a connector package on the disk. The same checks apply.
- A connector update is a new version folder. A session that is open continues with its version.
- For development, the environment variable `TABLOXIDE_CONNECTOR_DIR` names a folder with connector programs. Then no download and no signature check occurs. A release build ignores the variable.

## 6. Trust

A connector is a program with the permissions of the user. It gets the address and the password of a database. Thus:

- A connector with the signature of the Tabloxide project runs without a question.
- A connector with a different signature, or with no signature, needs a confirmation. The dialog names the publisher if a signature gives one, and it says that the connector can read the passwords and the data of its connections. The confirmation is for one version of one connector.
- The preferences list the installed connectors, with the version, the source, and a button that removes one.
- The signature uses a key of the project that is different from the code signature of the installers. The project does not have this key yet (section 9).

Limits that the design does not remove:

- Tabloxide does not put a connector in a sandbox. The confirmation is the only protection against a bad connector from a different source.
- The token protects the connector port from other programs of a different user. A program of the same user can read the environment of a process on some operating systems.

## 7. Effects on the code

| Part                        | Change                                                                                                                         |
| --------------------------- | ------------------------------------------------------------------------------------------------------------------------------ |
| `crates/connector-protocol` | New. The `.proto` file and the generated Rust code.                                                                            |
| `crates/connector-host`     | New. Start and stop of connector processes, the gRPC client as `DbAdapter` and `Session`, the index, the download, the checks. |
| `crates/connector-sdk`      | New. A library that makes a connector from a `DbAdapter` of this repository. A connector in Rust needs only a `main` function. |
| `connectors/duckdb`         | New. The DuckDB connector: the adapter that exists, with the SDK.                                                              |
| `crates/adapter-duckdb`     | Stays as a library. The core does not depend on it after the change.                                                           |
| `crates/core`               | `Engine` becomes a name, not a fixed list (backlog item F1).                                                                   |
| `src-tauri`                 | The state gets adapters from the connector host. New commands for install, list, and remove.                                   |
| `ui`                        | The connection form asks for a connector that is not installed. The preferences list the connectors.                           |
| CI and release              | Build each connector for each platform. Publish the connectors and the signed index file.                                      |

## 8. Stages

| Stage | Content                                                                                                                                                      | Needs from the product owner                  | Status      |
| ----- | ------------------------------------------------------------------------------------------------------------------------------------------------------------ | --------------------------------------------- | ----------- |
| 1     | The protocol file, the generated code, and its tests.                                                                                                        | Nothing                                       | Complete    |
| 2     | The SDK and the connector host. A scripted connector process runs the adapter operations through the host. MongoDB, not DuckDB, is the first connector (section 10). | Nothing | Complete |
| 3     | A measurement: the installer size and the speed of a large result, with DuckDB built in and as a connector. The result decides if the design continues.      | Nothing                                       | Not started |
| 4     | The core without DuckDB. `Engine` as a name. The connection form and the preferences for connectors. | Nothing | Complete, except the removal of DuckDB, which waits for stage 3. |
| 5     | The index file, the download, the checksum, the signature, and the install from a file. | A signature key and a place for the downloads | Complete. The first signed index is open. |
| 6     | The confirmation for connectors from a different source. A guide for people who build a connector. | Nothing | The confirmation and the guide are complete. The website page waits for the approval of its design. |

## 9. Open points

- **The signature key.** The key pair exists. The public key is in `crates/connector-host/keys/`, and the product owner keeps the private key. A rule for a second person with access to the key is open.
- **The place for the downloads.** Closed on 2026-11-25: refer to section 2 and section 10.
- **The measurement of stage 3.** A local file engine through a loopback connection is slower than in the process. If the difference is not acceptable for DuckDB, DuckDB can stay built in, and the design applies to the new engines only.
- **The workspace folder.** A DuckDB connection uses a path relative to the workspace. The connector gets the workspace folder in `OpenSession`. A connector from a different source then knows a path of the user.

## 10. MongoDB, the first connector

The product owner made these decisions on 2026-11-25:

- MongoDB is the first connector. It proves the connector host and the SDK. DuckDB stays built in.
- The user writes a subset of the MongoDB shell syntax, or a JSON command document. Tabloxide runs no JavaScript.
- This round includes the download from tabloxide.org.
- The app repository owns the guide for connector authors. A CI job copies it to the website repository.

### 10.1 Engine and query language

- `Engine` becomes a name (backlog item F1). `postgres` and `duckdb` stay valid names, so the profiles in the workspaces do not change.
- `Describe` gets new fields: the query language, the default port, and the editor mode. This is a minor change of protocol `v1`.
- The core keeps the guardrails. Thus the core knows each query language: `sql` with its dialects `sql-mysql`, `sql-tsql`, and `sql-oracle`, `mongodb-shell`, and `cypher`. A connector with a language that the core does not know gets the rule "ask before each run" (principle 4 of the backlog).
- The language gives the statement split, the statement at the cursor, the risk, the read check for pages, and the password check for the history.

### 10.2 MongoDB statements

| Form | Example |
| --- | --- |
| Collection method | `db.users.find({ age: { $gt: 30 } }).sort({ name: 1 }).limit(10)` |
| Other collection names | `db.getCollection("my-users").countDocuments({})`, `db.getSiblingDB("sales").orders.find()` |
| Database method | `db.createCollection("logs")`, `db.dropDatabase()` |
| Command document | `{ "count": "users" }`. The connector runs it with `runCommand`. |
| Shell commands | `use sales`, `show dbs`, `show collections` |

Values can be JSON, with keys without quotes and strings in single quotes. These constructors are available: `ObjectId`, `ISODate`, `new Date`, `NumberInt`, `NumberLong`, `NumberDecimal`, `UUID`, and `/regex/flags`.

A `;` or a line break ends a statement. A line that starts with `.` continues the statement of the line before it.

| Statement | Risk |
| --- | --- |
| `drop`, `dropDatabase`, `dropIndex`, `dropIndexes` | Drop |
| `deleteMany({})`, `remove({})` | Delete without a filter |
| `updateMany({}, …)`, `replaceOne({}, …)` | Update without a filter |
| `renameCollection`, `collMod` | Alter |
| `aggregate` with `$out` or `$merge` | Overwrite |
| A command document or a database method that the check does not know | Unchecked |

Only `find` and `aggregate` without `$out` and `$merge` give results that the grid can read in pages. `createUser`, `updateUser`, and `changeUserPassword` do not go into the history.

### 10.3 Results and catalog

- A document is a row. The columns are the top-level fields of the first page, with `_id` first. When the result has more pages, the last column is `(more fields)`. It holds the fields that the first page did not have, as JSON.
- A nested document or an array is a cell of the kind JSON, in relaxed Extended JSON.
- A schema is a database. A relation is a collection or a view. The columns of a collection come from a sample of 100 documents. The indexes come from `listIndexes`. A `$jsonSchema` validator is a check constraint.

### 10.4 Connector host and SDK

- `crates/connector-sdk` serves a `DbAdapter` as a connector. A connector in Rust needs only a `main` function.
- `crates/connector-host` finds the connectors, starts one process for each engine on the first use, and gives a `DbAdapter` for each engine. A process that stopped starts again on the next use.
- The connectors are in `connectors/<engine>/` of the repository. The MongoDB connector is `connectors/mongodb`.

### 10.5 Package and index

- A package is `tabloxide-connector-<engine>-<version>-<target>.tar.gz`. It holds the program and `connector.toml` (the engine, the version, the protocol, and the program name).
- The index has `issued` and `expires`. Tabloxide refuses an index that is older than the last index that it accepted, and an index after its expiry date.
- A tag `connector-<engine>-v<version>` starts the CI job. The job builds the packages, adds them to a GitHub release, and writes an index without a signature. The maintainer signs the index on their own machine and copies it to the website repository.

### 10.6 Guide and website

- The guide for connector authors is `docs/connectors/build-a-connector.md`. The app repository owns it, because it changes with the protocol.
- The workflow `website-sync.yml` copies the guide and `connector.proto` to the website repository on each change on `main`, and opens a pull request there. It writes `src/content/connectors/` and `public/connectors/v1/connector.proto`, and `source.json` with the commit and the version.
- The website renders the guide at `https://tabloxide.org/connectors/build`. The signed index is not part of the sync. The maintainer adds it by hand after the signature.

## 11. InfluxDB 3, the second connector

The product owner made this decision on 2026-11-28: the InfluxDB connector supports InfluxDB 3 with SQL. It does not connect to InfluxDB 1 or 2. This closes decision 6 of `Database Kinds Backlog.md` for item T5.

### 11.1 Why InfluxDB 3 and SQL

Each InfluxDB version has a different query language: InfluxQL for version 1, Flux for version 2, and SQL for version 3. Flux is in maintenance mode, and InfluxDB 3 does not have it.

The core knows SQL. Thus an InfluxDB 3 connection has each function of a SQL engine, without a change of the core. These functions are the statement split, the check of the risk, the history, the completion, the formatter, the charts, and the guide of the assistant. A connector for InfluxQL or Flux has a language that the core does not know. It gets the rule "ask before each run", and its statements do not go into the history.

### 11.2 Transport

- The connector uses Arrow Flight, a gRPC interface. Each InfluxDB 3 product has it: Core, Enterprise, and the cloud products. The HTTP query interface `/api/v3/query_sql` is only in Core and Enterprise, and it gives the columns of an empty result only in some formats.
- One statement is one `DoGet` request. The ticket is a JSON text with the database, the statement, and the query type `sql`, as the client libraries of InfluxDB 3 send it.
- The server sends the columns first, then batches of rows. The connector reads a batch only when a page needs it, thus the server stops while Tabloxide does not read.
- A cancel drops the request. The server then stops the statement.
- The query timeout is the limit for the start of a result: the columns and the first rows. After the start, the user decides when the next page comes. PostgreSQL and DuckDB have the same rule.
- The connection timeout is the limit for the connection and for the first answer of the server.
- The connector reads the product and the version from `/ping` on the same connection. A server without `/ping` gives the text "version not known".

### 11.3 Connection settings

| Field of the profile | Use |
| --- | --- |
| Host and port | The address of the server. The default port is 8181. A cloud product uses port 443. |
| Database | The database of the connection. It is necessary, because each request names one database. |
| Password | The token. The connector sends it as `authorization: Bearer <token>`. The form calls it "Token". |
| User | Not used. The form does not show it. |
| Extra parameters | None. The connector refuses a parameter. |

The TLS modes have the meanings of the PostgreSQL `sslmode` values, as for each engine:

| Mode | Behaviour |
| --- | --- |
| `disable` | A plain connection. |
| `prefer` | TLS without a check of the certificate. If the TLS connection does not open, a plain connection. After a TLS connection is open, the connector does not use a plain connection. |
| `require` | TLS without a check of the certificate. |
| `verify-full` | TLS with a check of the certificate chain and of the host name. The trusted certificates are those of the operating system and the list of Mozilla. |

Use `verify-full` for a cloud product. The modes `prefer` and `require` encrypt the connection, but they do not prove who the server is.

### 11.4 Statements

- The SQL of InfluxDB 3 is the SQL of Apache DataFusion. It only reads data: `SELECT`, `SHOW TABLES`, `SHOW COLUMNS`, and `EXPLAIN`. The server refuses `INSERT`, `UPDATE`, `DELETE`, and DDL. Data goes into InfluxDB with the line protocol, which this connector does not have.
- A read-only connection refuses each statement that does not start with a read word, before the statement goes to the server.
- A parse error of the server has a line and a column. The connector gives it as the position of the error.

### 11.5 Results and catalog

- A value is the text that Arrow writes for it. A time has the form `2026-11-28T16:13:20`. InfluxDB keeps times in UTC.
- The schema `iox` has the tables of the user. A table is a measurement. The schemas `system` and `information_schema` are system schemas.
- The columns come from `information_schema.columns`. For a measurement, the type has the role of the column after the type of the engine, for example `Dictionary(Int32, Utf8), tag`, `Float64, field`, or `Timestamp(ns), time`. The roles come from the table `system.influxdb_schema`. A server without that table gives only the types of the engine.
- The tags and the time have the mark of a key column, because they identify a row.
- "Show rows" of a measurement reads its newest rows: `ORDER BY time DESC`.

### 11.6 Plans

- `EXPLAIN` gives the logical plan and the physical plan as text. `EXPLAIN ANALYZE` runs the statement and gives the physical plan with the metrics of each step.
- The connector reads the physical plan into the common form. A line of the text is a step, and the indent is the depth. A plan text with a line that is not a step has no common form, and the user gets the original text. A text value with a line break in the statement gives such a plan. The settings and the metrics of a step are its fields. The rows are `output_rows`, and the time of a step is `elapsed_compute`.
- The plan has no cost and no row estimate, because DataFusion does not give them in this text.
- Two hints: a table that the statement reads for all times ("No time range"), and a step that wrote data to disk.

### 11.7 The application

- The engine list has InfluxDB 3 as an official connector to download.
- The form of the connection shows "Token" for the secret. It hides the user and the extra parameters.
- The formatter uses the PostgreSQL dialect for InfluxDB, because the SQL of DataFusion follows it.
- The guide of the assistant for SQL has a note for InfluxDB. The note says that SQL only reads, and that InfluxQL and Flux are not permitted. It also gives the roles of the columns, and it asks for a condition on `time` in each statement.

### 11.8 Open points

- **The default TLS mode.** A new connection has the mode `prefer`, as for each engine. The token is the full credential. Thus a person on the network who blocks TLS gets the token from the plain connection. A default of `require` for this engine prevents this, but a local server without TLS then needs a change of the mode. The product owner decides.
- **The first release.** The tag `connector-influxdb-v0.1.0` builds the packages. The signed index needs the signature of the product owner, as for MongoDB.
- **The cloud products.** The tests use InfluxDB 3 Core in Docker. InfluxDB 3 Enterprise, Cloud Serverless, Cloud Dedicated, and Clustered use the same interface, but no test proves them.
- **The list of databases.** A connection reads one database. A list of the databases of a server needs the HTTP interface of Core and Enterprise.
- **InfluxDB 1 and 2.** A connector with InfluxQL through the version 1 query interface can connect to them. It needs InfluxQL in the core for the full functions.
- **Writes.** The line protocol is not in the scope.

## 12. Neo4j, the third connector

The product owner made this decision on 2026-11-28: the Neo4j connector and the graph view come in one round. This is backlog items G2 to G7.

### 12.1 Cypher in the core

The core knows the language `cypher` (`crates/core/src/cypher/`). Thus a Neo4j tab gets the guardrails of a known language. Before, each statement of an unknown language needed a confirmation, and the history did not record it.

- A semicolon ends a statement. A semicolon in a string, in a name in backticks, or in a comment does not count.
- The risk check reads the tokens of a statement. It does not parse Cypher. A label, a property, a map key, and a parameter are not keywords.
- These are risks:
  - `DROP` and `CREATE OR REPLACE`.
  - A `DELETE`, `SET`, or `REMOVE` whose target has no condition. A condition is a property or an inline `WHERE` in the path of the target, or a `WHERE` that refers to a variable of that path. A path of `CREATE` is new, thus it has a condition. A map, a map projection, and a condition on a different path do not count.
  - `ALTER`, `RENAME`, `STOP`, `TERMINATE`, `GRANT`, `DENY`, and `REVOKE`.
  - `LOAD CSV`. This is the new risk `load-file`.
  - A procedure that is not in the list of procedures that only read.
- A result can stay open for pages only if the statement has no clause that writes and no unknown procedure.
- A variable with the name of a keyword, for example `delete`, counts as the keyword. This asks for a confirmation that is not necessary, which is the safe direction.
- A no-break space and other Unicode white space end a word, as in Neo4j.
- An administration command counts in each part of a statement, for example `TERMINATE` after `SHOW TRANSACTIONS`.

### 12.2 Bolt

The connector has its own Bolt 5 client (`bolt.rs`, `packstream.rs`). The Rust driver `neo4rs` 0.8 speaks Bolt 4. It gives no summary of a statement, thus no plan, no element ids of Neo4j 5, no columns of an empty result, and no cancel.

- The handshake asks for Bolt 5.0 to 5.8. A server without Bolt 5 gets the message that the connector needs Neo4j 5 or newer.
- Bolt 5.1 and newer log on with LOGON after HELLO. Bolt 5.0 has the password in HELLO.
- A read can stop for a cancel without a loss: the bytes of a message that is not complete stay in a buffer.
- The decoder refuses a message larger than 256 MiB, values nested more than 128 levels deep, and more than 4 million values in one message. It also refuses a list or a map that is longer than its message.
- A write that stops halfway marks the connection as broken.

### 12.3 Statements

- Each statement is a transaction of its own (auto-commit). The connector sends RUN and the first PULL of 1000 rows together.
- A page asks for more rows with PULL only when the grid needs them.
- A cancel and the end of the query timeout send RESET. The server stops the statement and undoes its changes. The measured time of a RESET was 0.09 seconds.
- The query timeout is the limit for the start of a result, as for the other engines. The connector does not send it as the transaction timeout of the server, because the server also counts the time between two pages.
- A request whose answers did not come, for example a page request that the service stopped, gets a RESET before the next request. An answer IGNORED, and a failure of DISCARD, also get a RESET. Thus the connection stays usable.
- The close of an open result sends DISCARD. A new statement while the server still has rows ends the old result first. The server refuses a RUN in that state.
- A read-only connection sends the access mode `r`. The server refuses each write.
- The summary gives the counters of a change, for example "2 nodes created", and the warnings of the server. They are messages of the statement.
- A syntax error gives its position from the line and the column of the message.

### 12.4 Values

| Value | Cell |
| --- | --- |
| Node | JSON: `{"id", "labels", "properties"}`. `id` is the element id of Neo4j 5. |
| Relationship | JSON: `{"id", "type", "start", "end", "properties"}` |
| Path | JSON: `{"nodes", "relationships"}`. Each relationship has its ends in its own direction. |
| List, map | JSON |
| Date, time, date and time, duration, point | The text of Cypher, for example `2024-01-02T03:04:05.123+01:00` and `P1Y2DT3H` |
| Float | `1.0`, as Cypher writes it |

A column of Cypher has no type. The type of a column comes from the values of its first 1000 rows: `NODE`, `RELATIONSHIP`, `PATH`, `INTEGER`, and the other names of Cypher. A column with more than one type is `ANY`.

A time with a named zone shows in UTC with the name of the zone, because the connector has no time zone database.

### 12.5 Catalog

- The schema `nodes` has a relation for each label (`db.labels()`). The schema `relationships` has a relation for each type (`db.relationshipTypes()`).
- The properties come from a sample of 100 nodes or relationships, with `valueType()` of Neo4j 5.13. A server without `valueType()` gives the names only. The detail has `columns_from_sample`.
- The indexes and the constraints come from `SHOW INDEXES` and `SHOW CONSTRAINTS`, with the label as a parameter. A node key marks its properties as key columns.
- A relationship type has its patterns as constraints of the kind `other`, for example `(:Person)-[:ACTED_IN]->(:Movie)`.
- A label or a type in a statement of the connector is in backticks. A backtick in the name doubles. A name with a backslash goes into the statement as a parameter, because an old parser of Cypher reads a Unicode escape also in backticks.

### 12.6 Plans

- `EXPLAIN` gives the field `plan` of the summary. `PROFILE` gives the field `profile` with the rows and the database hits of each step. The rows of `PROFILE` do not stay in the memory of the connector.
- The cost unit is the database hit. Neo4j Community gives no time for each step.
- The original text is the table of the plan that Neo4j writes.
- Hints: a read of all nodes, a Cartesian product, and an Eager step. A label scan below a filter on a property gives the hint "No index for the filter".

### 12.7 Graph view

The graph view (backlog item G5) draws the nodes and the relationships of a result. `Visualization Design.md`, section 15.12, gives the view.

### 12.8 Open points

- **The first release.** The tag `connector-neo4j-v0.1.0` builds the packages. The signed index needs the signature of the product owner.
- **Clusters.** The connector does not route (`neo4j://`). It connects to one server. Neo4j Aura routes on the server.
- **Other servers with Bolt.** Memgraph and other servers with Bolt 5 can work. No test proves them.
- **Explicit transactions.** A script cannot have one transaction over more than one statement.
- **Time zones.** A named time zone needs a time zone database in the connector.
- **The review of 2026-11-28.** An independent review found three serious defects and seven of medium severity. All are corrected. Open from it: the graph view does not offer itself for a column of the type `LIST` or `ANY`, for example `RETURN nodes(p)`.

## 13. Changes of rows in the grid

### 13.1 The interface

The `Session` trait has three operations for the changes of rows. PostgreSQL and DuckDB use the SQL code of `crates/core/src/edit/`. A connector has its own code behind the same operations.

| Operation | Function |
| --- | --- |
| `check_edit` | Tells if the grid can change the rows of a result. The answer is a target or a cause. |
| `edit_statements` | Writes the statements of the changes in the language of the engine. It runs nothing. |
| `apply_edits` | Commits the changes. Each change must change exactly one row. |

The target tells the UI what the result allows:

- `can_update`, `can_delete`, and `can_insert`. For example, InfluxDB 3 allows only new rows.
- `is_atomic`: `true` if the commit is one transaction. Without a transaction, the changes run one by one and stop at the first failure. The answer then has the rows of the changes that stay, and the UI shows them as committed. A commit without a transaction always asks the user first.
- `detail`: data of the connector for its own commit. The UI sends it back and does not read it.

### 13.2 Protocol

Minor version 4 adds the operations `CheckEdit`, `EditStatements`, and `ApplyEdits`, and the capability `row_edit`. A connector of an earlier minor version answers with the status UNIMPLEMENTED. Tabloxide then tells the user to update the connector.

### 13.3 MongoDB

- The result of `find()` with optional `sort()`, `skip()`, and `limit()` can change. The result needs `_id`. The fields `_id` and `(more fields)` cannot change.
- The grid shows `_id` as text, and a number and a string can have the same text. The commit thus looks for the document with each possible value of the text (`$in`). It continues only with exactly one document, and then it uses the real `_id`.
- A changed field keeps the BSON type of its current value. A field that the document does not have gets the type that the shell reads from the text.
- The commit uses a transaction if the server is a member of a replica set or a router of a sharded cluster (`hello`). On a single server, the changes run one by one.
- The commit runs as a task with owned values, because the driver calls borrow a client session.

### 13.4 Neo4j

- The result of `MATCH (v[:Label…] [{…}]) [WHERE …] RETURN … [ORDER BY …] [SKIP …] [LIMIT …]` can change. A small tokenizer reads the statement (strings, names in backticks, comments). A clause word at the top level after MATCH makes the result read-only. `WITH` after `STARTS` or `ENDS` is an operator.
- Each RETURN item is `v`, `v.name`, or `elementId(v)`. The target columns are `node`, `property:<name>`, and `id`. The key is the node column, else the `id` column. The `id` column cannot change. `detail` has the labels of the pattern as a JSON list, for CREATE.
- The commit is one explicit Bolt transaction: `BEGIN`, the statements, `COMMIT`. A failure, a cancel, and the end of the query timeout send `RESET`, which undoes the transaction.
- An update first reads the node by its element id in the transaction. A changed property keeps the type of its current value. A temporal value goes to the server as text in its function, for example `date($p1)`. A property without a value gets the type that JSON gives the text.
- The JSON of a node column sets the changed properties, deletes the missing properties, and adds and deletes labels. A property cell of the same row wins over the node cell.
- The server checks the relationships of a deleted node only at `COMMIT`. Thus the commit counts the relationships before each `DELETE`, so that the error has the row of the change.
- The statements for the user have the parameters as literals. They read the current nodes for the types, as the commit does.

### 13.5 InfluxDB 3

- InfluxDB 3 has no UPDATE and no DELETE of single points. The target thus has `can_update` and `can_delete` set to false, and an empty key.
- The result of `SELECT <columns> FROM <measurement>` in the schema `iox` can get new rows. The check uses the source parser of the core. Each result column must be a column of the measurement. The result needs a field column.
- The role of a column comes from its Arrow type in `information_schema.columns`: `Dictionary(Int32, Utf8)` is a tag, the `Timestamp` column `time` is the time, and `Int64`, `UInt64`, `Float64`, `Utf8`, and `Boolean` are fields. `detail` has the role of each result column as a JSON list. A column of a different type cannot change.
- The commit writes all lines in one request to `/api/v3/write_lp` with `precision=nanosecond` and `accept_partial=false`. The request goes through the gRPC channel of the session, as `/ping` does. The server writes all lines or no line. The `line_number` of a refusal gives the failed change.
- A line without a time gets the time of the commit plus its position in nanoseconds. Thus two new rows of one series stay two points.
- After the write, the commit reads each new row back by its time and its tags. If the read gives no single row, the row has the texts of the cells.
- The statements for the user are the lines. A line without a time has no time, as in the line protocol.

## 14. MySQL, the fourth connector

The product owner made these decisions on 2026-11-30: connectors for MySQL, SQL Server, and Oracle, in this sequence, each with grid changes. The MySQL connector uses the driver `mysql_async`. This is backlog item R1.

### 14.1 The SQL dialects in the core

- The splitter, the risk check, and the source parser of the grid know the dialects of MySQL, SQL Server, and Oracle (`sql::Dialect`). The query languages `sql-mysql`, `sql-tsql`, and `sql-oracle` select them. `QueryLanguage::is_sql` is `true` for each of them.
- MySQL: backticks, `#` comments, `--` only before white space, and backslash escapes in strings. A `DELIMITER` line changes the end of a statement, also directly after a word (`END$$`). A routine body counts `BEGIN … END` and the compound statements `IF`, `LOOP`, `REPEAT`, `WHILE`, and `CASE` at the start of a statement.
- SQL Server: `[ ]` names. A line with only `GO` (and an optional count) ends a statement. A batch with `DECLARE`, `IF`, `WHILE`, or `BEGIN … END` (not `BEGIN TRANSACTION`), and `CREATE` or `ALTER` of a procedure, a function, or a trigger, runs up to a `GO` line or the end.
- Oracle: `q'[ ]'` strings. A line with only `/` ends a statement. A PL/SQL block (`DECLARE`, `BEGIN`) and `CREATE` of a PL/SQL unit run up to a `/` line or the end, and keep their last semicolon.
- A PL/SQL block or a T-SQL batch with a destructive verb gets the risk `unchecked`, because the check does not read each statement in it.

### 14.2 The connection task

- A result of `mysql_async` borrows the connection while the user reads its pages. Thus one task owns the connection, and the session sends it jobs (`worker.rs`). The job of a statement sends the start of the result, and then reads one page for each request of the result stream.
- The protocol has no cancel message. A cancel and the end of the query timeout open a second connection with the same options and send `KILL QUERY <id>`. The interrupted statement fails with error 1317, and the session maps it to `cancelled` or `timed out`.
- A result that closes before its end gets `KILL QUERY`, and the job reads the rest of the result.

### 14.3 Connection settings

- Host and port, or a Unix socket file. The database is optional. A user is necessary. The connector has no extra parameters.
- `prefer_socket` is off, so that the driver does not change to the socket of a local server without the TLS mode of the profile.
- The TLS modes are those of PostgreSQL. `prefer` tries a plain connection only if the server has no TLS. The mode `verify-full` uses the roots of the system and of Mozilla.
- `client_found_rows` is on. Thus an UPDATE counts the rows that it finds, also when no value changes. The commit of the grid needs that count.
- A read-only profile sets `transaction_read_only` in the session. The connector also refuses each statement that does not start with a read word.

### 14.4 Results and catalog

- The text protocol gives each value as text. A binary column (character set 63) shows as `0x…`, and `BIT` as `b'101'`. `JSON` has character set 63 too, but it is text.
- The warnings of a statement come from `SHOW WARNINGS` and are messages of the statement. The info text, for example "Rows matched: 1  Changed: 0", is a message too.
- `CALL` with more than one result set shows the first one and a message.
- The catalog reads `information_schema`. A schema is a database. The databases of the server are system schemas.

### 14.5 Plans

- `EXPLAIN FORMAT=TREE` gives the estimate, and `EXPLAIN ANALYZE` the measurement. Each line is one step. Its indentation gives its level.
- The cost and the time of MySQL include the child steps. The plan view gets the step without its children. Its cost is the cost minus the costs of the children. Its time is the time of one loop times the loops, minus the times of the children.
- MariaDB has no tree plan. It gets `EXPLAIN FORMAT=JSON` and `ANALYZE FORMAT=JSON` as text only.

### 14.6 Changes in the grid

- The check uses the source parser of the core with the MySQL dialect. A statement without a database gets `DATABASE()`. A view cannot change. A table of InnoDB, NDB, RocksDB, or TokuDB commits in one transaction. Other engines, for example MyISAM, run the changes one by one.
- `detail` has the write form of each column (`text`, `hex`, `bits`). It also has the position of the `AUTO_INCREMENT` key column. Geometry, vector, and generated columns cannot change.
- MySQL has no `RETURNING`. The commit reads each changed row back by its key, in the same transaction. It uses the text protocol, so that the row has the text of the grid. The key values go into session variables first. A new row without its key uses `LAST_INSERT_ID()`.
- Each statement must find exactly one row. Else the change fails, and the transaction rolls back.

### 14.7 Open points

- **The first release.** The tag `connector-mysql-v0.1.0` builds the packages. The signed index needs the signature of the product owner.
- **MariaDB.** No test proves MariaDB. Its plans are text only.
- **Authentication plugins.** The driver knows `caching_sha2_password`, `mysql_native_password`, and `mysql_clear_password`. Kerberos and LDAP are not in the scope.

## 15. SQL Server, the fifth connector

The SQL Server connector uses the driver `tiberius` with TDS 7.3 and rustls. This is backlog item R3. The T-SQL dialect of the core is in section 14.1.

### 15.1 The connection task and the stop

- As for MySQL, one task owns the connection, because a result stream of `tiberius` borrows it (section 14.2).
- TDS has a stop message: the Attention signal. `Client::cancel_query` sends it, but it needs the connection. Thus a cancel and the end of the query timeout are a signal to the active job (`Signal::guard`). The job drops the stream and sends the Attention. The server stops the batch, and the connection stays usable.
- `cancel_query` of `tiberius` 0.13.0 reads only one message after the Attention. The server sends the acknowledgement in the next message. The workspace thus uses a patched copy in `vendor/tiberius` (`vendor/tiberius/PATCHES.md`), until a release has the fix. The fork `tiberius-ng` has the same fault.
- A result that closes before its end gets the Attention too.

### 15.2 Connection settings

- Host and port, a SQL Server login, and an optional database. A named instance needs the SQL Server Browser, which the connector does not use. Windows and Microsoft Entra ID authentication are not in the scope (backlog item R9).
- The TLS modes: `disable` is no encryption, and `prefer` is encryption if the server has it. `require` is encryption without a check of the certificate. `verify-full` checks the certificate with the roots of the system.
- A redirection of the server, for example in Azure SQL, opens the new address, a maximum of two times.
- SQL Server has no read-only session. A read-only profile asks for a readable secondary replica (`ApplicationIntent=ReadOnly`), and the connector runs only `SELECT` and `WITH` statements without a write word.

### 15.3 Results and catalog

- The connector writes the text of each value itself. The date and time types get the digits of their scale. `datetimeoffset` gets the local time and the offset. Binary values show as `0x…`, and `bit` as `1` or `0`.
- `tiberius` does not pass on the DONE and INFO tokens. Thus the row count of a statement without rows comes from `SELECT @@ROWCOUNT` after it, and `PRINT` gives no message.
- A batch with more than one result set shows the first one. The job reads the rest of the batch, so that its other statements run.
- The catalog reads the `sys` views of the database of the connection. The schemas of the fixed database roles are system schemas.

### 15.4 Plans

- `SET SHOWPLAN_XML ON` gives the estimated plan without a run. `SET STATISTICS XML ON` runs the statement and adds a result set with the actual plan. The job turns the option off again after each plan, also after a failure.
- A small reader of `quick-xml` makes the XML into elements. Each `RelOp` is a step. Its child steps are the `RelOp` elements below it, without other steps between them.
- The cost and the time of SQL Server include the child steps. The plan view gets the cost and the time of the step without its children. A step without measured values, for example `Compute Scalar`, gets the values of its first child.
- The missing indexes of the plan and the warnings of the steps become hints.

### 15.5 Changes in the grid

- The check uses the source parser of the core with the T-SQL dialect, which accepts `TOP`. A statement without a schema gets `SCHEMA_NAME()`. A view and a temporary table cannot change.
- An identity column and a computed column cannot change, but an identity key finds the row. Columns of `geography`, `geometry`, `hierarchyid`, `sql_variant`, and `rowversion` cannot change, and they cannot be a key.
- Each change is one batch through `sp_executesql`, with `SELECT @@ROWCOUNT` after the statement. An insert also reads `SCOPE_IDENTITY()`, which works only in its own batch. The commit then reads the row back by its key.
- The transaction statements run as plain batches. In `sp_executesql`, the server refuses a change of the transaction count.
- The values go as `nvarchar` parameters, and SQL Server converts them. A binary column gets a `varbinary` parameter. A value of `datetime` and `smalldatetime` gets a `T` between the date and the time, so that the date format of the session language does not change it.

### 15.6 Open points

- **The first release.** The tag `connector-sqlserver-v0.1.0` builds the packages. The signed index needs the signature of the product owner.
- **The patched driver.** Remove `vendor/tiberius` when a release of `tiberius` has a correct `cancel_query`.
- **Messages.** `PRINT` and the warnings of the server need the INFO tokens, which `tiberius` does not pass on.
- **Azure.** No test proves Azure SQL Database or Azure SQL Managed Instance.


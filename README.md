# Tabloxide

Tabloxide is a cross-platform SQL client with built-in Git. It uses Tauri 2, a React and TypeScript UI, and a Rust backend.

Phase 1 of `docs/Implementation Plan.md` (milestones M0 to M6) is complete in code. Phase 2 is in work, and its milestones M7, M8, and M9 are complete in code. The database engines are PostgreSQL and DuckDB.

## Functions

- **Database engines:** PostgreSQL servers and DuckDB database files. A connection selects its engine. MongoDB, InfluxDB 3, Neo4j, MySQL, and SQL Server come as connectors, which are separate programs.
- **DuckDB:** A DuckDB connection opens a database file, or a database in memory with the file name `:memory:`. A statement can read the CSV, Parquet, and JSON files of the workspace folder directly, for example `SELECT * FROM 'data.csv'`.

- **Navigation:** The title bar has a menu bar with the menus File, Connections, Git, View, and Help. It also has widgets for the project, the connection of the tab, and the Git branch, and a command palette (`Ctrl+K`). Help › Search or run a command also opens the palette. The tool strip on the left selects the sidebar view: files, connections, schema, Git, history, or assistant sessions. The tool strip on the right shows the assistant.
- **View:** The View menu shows or hides each panel and puts the results below or beside the editor. It also selects a layout, a density (comfortable or compact), a zoom, and a theme: system, light, dark, neon, or high contrast. The preferences have the same settings for the theme, the density, and the layout.
- **Panels:** The side view, the editor, the results, and the assistant each have the buttons **Maximize** and **Hide** at the end of their header. A maximized panel fills the window, and **Restore** or `Ctrl+Shift+M` shows the layout again. The editor can hide when the results show in their own panel.
- **Layouts:** View › Layout › Edit layout opens the layout editor. A custom layout sets the visible panels, the side of the sidebar, and two sizes. It also sets the place of the results (below, beside, or a tab in the editor) and of the assistant. Drag a panel to a slot in the preview, or move it with the menu of its handle.
- **Workspace:** A workspace is a folder with your SQL files. The file `tabloxide.toml` in that folder holds the connection definitions without secrets.
- **Connections:** Add, edit, duplicate, delete, test, tag, and filter connections. A password is in the credential store of the operating system, or it comes from an environment variable.
- **Editor:** SQL editor with tabs for files and for buffers without a file. Each tab has its own database session.
- **Completion:** The editor completes keywords, and the schemas, tables, views, and columns of the connected database. After a table alias and a dot, it offers the columns of that table.
- **Plan view:** **Explain** (`Ctrl+E`, a button in the editor bar) shows the plan of the statement at the cursor as a tree. **Explain and measure** (`Ctrl+Shift+E`) runs a statement that reads data, after a confirmation, and shows the measured time of each step. **Original** shows the plan as the database gives it. Each result, a slow query, and each history entry also have an **Explain** link. The plan of each engine comes from its adapter or its connector, also for MongoDB. The view marks the three costliest steps, and each step where the actual rows are 10 times more or fewer than the estimate. Each step has a plain explanation, hints about probable causes of a slow statement, and all fields of the database, each with its explanation.
- **Formatting and snippets:** **Format** formats the selection or all text in the dialect of the connection. **Save as snippet** saves SQL as a file in `.tabloxide/snippets/` of the workspace. Type the name of a snippet in the editor to insert it. In a snippet file, `${name}` marks a field, and the Tab key moves to the next field.
- **Results:** Result grid with virtual rows and virtual columns, sort, column resize, column visibility, and copy. Export of a result to a CSV file.
- **Edit rows:** Change cells, delete rows, and add rows in the grid. This is possible for a PostgreSQL, DuckDB, MySQL, or SQL Server table, a MongoDB collection, and Neo4j nodes. For an InfluxDB 3 measurement, you can only add rows. A commit writes the changes in one transaction if the database has transactions.
- **History:** Query history with a search. The history is in the application data directory, not in the workspace.
- **Schema:** Schema browser with tables, views, columns, indexes, and constraints.
- **Git:** Status, stage, unstage, discard, diff, commit, fetch, pull, and push. The application uses the `git` executable of the system.
- **Git credentials:** When Git or SSH needs a user name, a password, or a passphrase, the application asks you in a dialog. Fetch, pull, push, and clone show the progress of Git.
- **External changes:** The application watches the workspace folder. It updates the file tree, the open tabs, and the Git status after a different program changed files.
- **Branches:** Create, switch, rename, and delete.
- **Commit history:** The commits of the current branch, with the files and the diff of each commit.
- **Merge conflicts:** A side-by-side view for each file with a conflict. You edit the result, or you copy blocks from the incoming version. You can abort the merge.
- **AI assistant:** A side panel that writes SQL for the schema of the connected database. It also analyzes the execution plan of a statement. Each conversation is a session, and a session can open in its own editor tab. It uses the Claude API of Anthropic with your API key. Refer to [AI assistant](docs/user/assistant.md).
- **Safety:** Confirmation before a run. The preferences have one rule for each environment (development, staging, production): never, before a destructive statement, or before each run. Read-only connections.

## Install

A release has installers for Linux (`.deb`, `.rpm`, `.AppImage`), macOS (`.dmg`), and Windows (`.msi`, `-setup.exe`). The file `SHA256SUMS.txt` in the release has the checksum of each installer.

The installers have no code signature. macOS and Windows show a warning for an application without a signature.

To use the Git functions, install Git and make sure that `git` is in the `PATH`. A passphrase prompt for an SSH key needs OpenSSH 8.4 or later. On Linux, the credential store needs a Secret Service, for example GNOME Keyring or KWallet.

## Documentation

- [Install Tabloxide](docs/user/install.md): the procedures for Linux, macOS, and Windows, the update, the removal, and the data locations.
- [AI assistant](docs/user/assistant.md): the setup, the data that a request sends, and the procedures.
- [Charts](docs/user/charts.md): the chart of a result, its settings, the saved views, and the image export.
- [Edit rows in the grid](docs/user/edit-rows.md): the results that you can change, the new rows, the commit, and the failures.
- [Side views](docs/user/side-views.md): the parts, the keys, and the states of the Files, Schema, Git, History, and Sessions views, and the dialog of the database connections.
- [Connector design](docs/Connector%20Design.md): how a separate program connects Tabloxide to a database engine.
- [Backlog for more kinds of databases](docs/Database%20Kinds%20Backlog.md): the work to support relational, graph, time-series, document, and vector databases.
- [InfluxDB 3](docs/user/influxdb.md): the connection settings, the SQL of InfluxDB, the catalog, and the plans.
- [Neo4j](docs/user/neo4j.md): the connection settings, Cypher, the graph view, the catalog, and the plans.
- [MySQL](docs/user/mysql.md): the connection settings, the SQL of MySQL, routines, the catalog, the plans, and the grid.
- [SQL Server](docs/user/sqlserver.md): the connection settings, T-SQL with batches and `GO`, the catalog, the plans, and the grid.
- [Troubleshooting](docs/user/troubleshooting.md): known problems and their solutions.
- [Contribute to Tabloxide](CONTRIBUTING.md): the rules and the checks for a change.
- [Security policy](SECURITY.md): how to report a vulnerability.

## Keyboard shortcuts

| Keys                                                   | Function                                                                      |
| ------------------------------------------------------ | ----------------------------------------------------------------------------- |
| `Ctrl+Enter`                                           | Runs the selection, or the statement at the cursor.                           |
| `Ctrl+Shift+Enter`                                     | Runs all statements of the tab.                                               |
| `Ctrl+S`                                               | Saves the file of the tab.                                                    |
| `Ctrl+F`                                               | Opens the search in the editor.                                               |
| `Ctrl+Space`                                           | Opens the completion list in the editor.                                      |
| `Shift+Alt+F`                                          | Formats the selection, or all text of the tab.                                |
| `F1`                                                   | Shows all keyboard shortcuts, with a search.                                  |
| `Ctrl+K`                                               | Opens the command palette. Type `>` for commands, `@` for schema objects.     |
| `Ctrl+T`                                               | Opens a new query tab.                                                        |
| `Ctrl+O`                                               | Opens a file of the workspace.                                                |
| `Ctrl+Alt+S`                                           | Saves all files.                                                              |
| `Ctrl+B`                                               | Shows or hides the sidebar.                                                   |
| `Ctrl+J`                                               | Shows or hides the assistant.                                                 |
| `Ctrl+R`                                               | Shows or hides the results.                                                   |
| `Ctrl+,`                                               | Opens the preferences.                                                        |
| `Ctrl+Shift+N`                                         | Opens the form for a new connection.                                          |
| `F5`                                                   | Reads the schema of the connection again.                                     |
| `Ctrl+Shift+K`                                         | Pushes the commits of the current branch.                                     |
| `Ctrl+D`                                               | Shows the Git changes.                                                        |
| `Ctrl++`, `Ctrl+-`, `Ctrl+0`                           | Zoom in, zoom out, and reset the zoom.                                        |
| `F11`                                                  | Full screen.                                                                  |
| `Ctrl+Q`                                               | Quits the application.                                                        |
| Arrow keys, `Home`, `End`, `Escape` in a menu          | Move between the items and the menus. `Right` opens a submenu.                |
| Arrow keys, `Home`, `End`, `Page Up`, `Page Down`      | Move the selected cell in the result grid.                                    |
| `Ctrl+C` in the result grid                            | Copies the selected cell.                                                     |
| `Alt+Shift+Left`, `Alt+Shift+Right` in the result grid | Change the width of the column of the selected cell.                          |
| `F2` or `Enter` in the result grid                     | Changes the selected cell.                                                    |
| `Delete` in the result grid                            | Marks the selected rows for a delete, or clears the mark.                     |
| `Insert` in the result grid                            | Adds a new row at the end of the grid.                                        |
| `Left`, `Right`, `Home`, `End` on an editor tab        | Move to a different editor tab.                                               |
| `Delete` on an editor tab                              | Closes the editor tab.                                                        |
| `F6`, `Shift+F6`                                       | Move the focus to the next or the previous area of the window.                |
| Arrow keys, `Home`, `End` in a side view               | Move between the rows. In a tree, `Right` opens a node, and `Left` closes it. |
| `Space`, `Enter`, `Ctrl+Enter` in a side view          | Show the detail of the row, do its primary action, or do its second action.   |
| `F2`, `Delete`, `F5` in a side view                    | Rename the row, delete the row after a confirmation, or read the data again.  |
| `Shift+F10`, `Ctrl+F` or `/`, `Esc` in a side view     | Open the context menu, move to the filter, or close the preview tab.          |
| Letters and digits in a side view                      | Move to the next row that starts with the typed text.                         |
| `Enter` in the request field of the assistant          | Sends the request. `Shift+Enter` adds a line.                                 |
| `Escape`, then `Tab` in the editor                     | Moves the focus out of the editor.                                            |
| `Escape`                                               | Closes a dialog.                                                              |

On macOS, use `Cmd` in place of `Ctrl`.

## Security

- A password is never in a file of the workspace, in the history, or in an error message.
- The history does not record the text of a statement that can contain a password.
- A Git message that the application shows has no user and no password in its URLs.
- The application sends your answer to a credential prompt of Git only to Git. It does not store the answer and does not write it to a log. To store a credential, configure a credential helper or an SSH agent for Git.
- The file tree and the editor read and write files only in the workspace folder.
- The AI assistant sends data to Anthropic only when you send a request or select "Analyze plan". A request has the structure of the database, the conversation, and the plan text. It has no rows, no passwords, and no connection settings. [AI assistant](docs/user/assistant.md) gives the full list.
- The API key of the AI assistant is in the credential store of the operating system. It is not in a file, in the preferences, or in an error message.
- The application never runs SQL that the AI assistant wrote. You insert it into the editor and run it.
- A DuckDB statement can read and write files on your disk, and it can install and load extensions. Do not run a script that you do not know against a DuckDB connection.
  - The application asks before `COPY ... TO`, `EXPORT DATABASE`, `INSTALL`, and `LOAD`, unless the rule of the environment in the preferences is "Never".
  - DuckDB does not install an extension from the network automatically. You must use `INSTALL`.
- A read-only DuckDB connection is a real restriction. A statement cannot change the mode.
- A read-only PostgreSQL connection is a protection against mistakes. It is not a security control, because a statement can set the session back to read-write. For a real restriction, use a database user that has only read permissions.

## Requirements

- Rust (stable). `rust-toolchain.toml` selects the toolchain.
- A C++ compiler. The build compiles DuckDB from source. The first build takes approximately 7 minutes longer on a machine with 16 processor cores.
- Node.js 20.19 or later, or 22.12 or later. `.nvmrc` selects Node.js 26.13.1.
- pnpm 9.
- Docker, only for the database tests.
- The Tauri 2 system libraries for your operating system.

On Ubuntu or Debian, install the system libraries with this command:

```sh
sudo apt-get install -y libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev \
  librsvg2-dev libssl-dev libxdo-dev build-essential curl file
```

For other operating systems, refer to <https://tauri.app/start/prerequisites/>.

## Commands

Run these commands from the repository root.

| Command          | Function                                               |
| ---------------- | ------------------------------------------------------ |
| `pnpm install`   | Installs the Node.js dependencies.                     |
| `pnpm dev`       | Starts the application in development mode.            |
| `pnpm build`     | Builds the application and the installers.             |
| `pnpm test`      | Runs the UI tests and the Rust tests.                  |
| `pnpm lint`      | Runs oxlint and clippy.                                |
| `pnpm typecheck` | Checks the TypeScript types.                           |
| `pnpm format`    | Formats the TypeScript code and the Rust code.         |
| `pnpm bindings`  | Generates `ui/src/bindings.ts` from the Rust commands. |

### Database tests

The integration tests of the PostgreSQL adapter start a PostgreSQL server in Docker. They do not run with `pnpm test`. Run them with this command:

```sh
cargo test -p tabloxide-adapter-postgres -- --ignored
```

The connectors have the same kind of tests. They start MongoDB, InfluxDB 3 Core, Neo4j, MySQL, and SQL Server in Docker:

```sh
cargo test -p tabloxide-connector-mongodb -- --ignored
cargo test -p tabloxide-connector-influxdb -- --ignored
cargo test -p tabloxide-connector-neo4j -- --ignored
cargo test -p tabloxide-connector-mysql -- --ignored
cargo test -p tabloxide-connector-sqlserver -- --ignored
```

## Repository layout

| Path                        | Contents                                                              |
| --------------------------- | --------------------------------------------------------------------- |
| `crates/core`               | Domain types, adapter interface, statement splitter, script runner    |
| `crates/adapter-postgres`   | PostgreSQL adapter                                                    |
| `crates/adapter-duckdb`     | DuckDB adapter                                                        |
| `crates/git`                | Wrapper for the system `git` executable                               |
| `crates/workspace`          | Project configuration, local state, history, secret references        |
| `crates/assistant`          | AI assistant: schema text, request text, client for the Claude API    |
| `crates/connector-protocol` | The gRPC contract between Tabloxide and a database connector          |
| `crates/connector-host`     | Signature check of connectors; later the start of connector processes |
| `src-tauri`                 | Tauri commands and application wiring                                 |
| `ui`                        | React application                                                     |
| `docs`                      | Feature backlog, implementation plan, and user documentation          |

## Release

1. In `CHANGELOG.md`, change the title `## Unreleased` to the version and the date, for example `## 0.1.0 (2026-12-01)`. Add a new, empty section `## Unreleased` above it. Commit the change.
2. Push a tag for that version, for example `v0.1.0`.
3. The workflow `.github/workflows/release.yml` builds the installers on the three platforms. It makes a draft release with the installers, `SHA256SUMS.txt`, and the section of the version from `CHANGELOG.md`. The workflow stops if `CHANGELOG.md` has no section for the version.
4. Examine the draft, then publish it.

`docs/release.md` tells you how to add the signing keys and the certificates. With them, the workflow signs the installers and makes the update files.

## TypeScript bindings

`tauri-specta` generates `ui/src/bindings.ts` from the Rust commands. Do not edit this file. After you change a command or a command type, run `pnpm bindings` and commit the result. CI fails if the file is not current.

## Troubleshooting

### `symbol lookup error` in the VS Code terminal on Linux

If VS Code is a snap package, its terminal sets GTK variables that point into the snap. The application then stops at startup with a `symbol lookup error`. Start the application from a terminal outside VS Code, or unset the variables first:

```sh
unset GTK_PATH GTK_EXE_PREFIX GIO_MODULE_DIR GSETTINGS_SCHEMA_DIR \
  GDK_PIXBUF_MODULE_FILE GDK_PIXBUF_MODULEDIR LOCPATH
```

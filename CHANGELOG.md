# Release notes

This file lists the changes of each release that a user can see. The newest release is first.

The section `Unreleased` collects the changes after the last release. Before you push a release tag, change its title to the version and the date, for example `## 0.1.0 (2026-12-01)`. The release workflow copies the section of the tag into the release.

## Unreleased

## 0.1.0 (2026-12-01)

This is the first release.

### Charts

- A result with rows has a view switch with **Grid** and **Chart**. The chart shows the loaded rows as a line chart, an area chart, a bar chart, a scatter plot, a histogram, or a single value.
- Tabloxide proposes a chart from the types of the columns, for example a line chart for a date column with number columns. You can change the chart type, the columns of the axes, a series column, an aggregate, the stack, and the scale.
- Notes above the chart tell you when the chart does not show the complete result. Examples are the first 100,000 of 5,000,000 rows, and cells that are not numbers. **Load all rows** loads an open result to the row limit.
- A chart groups for you. If the values of the horizontal axis repeat, it shows the sum for each value and tells you so. **Group by** combines the dates of an hour, a day, a week, a month, or a year. **Number of rows** counts rows without a column.
- **Sort** puts the categories in the sequence of their names or their values.
- One sentence above the chart says what the chart shows. Each list of columns shows the type of a column. A warning about the cells of a column is below the setting of that column.
- A result with only text columns gets a bar chart of the number of rows.
- The strip **Suggested charts** shows a maximum of four charts that fit the columns. A selection replaces the chart settings.
- The chart settings are in a panel at the right of the chart. **Settings** shows or hides it. The chart type has one button for each type, and a type that cannot show the columns gives the cause.
- Each column of the vertical axis has its own aggregate, for example the sum of one column and the mean of a second one.
- The header of a column in the grid has a menu with **Chart the column** and **Add to the chart**. Hold Ctrl and click headers to select columns, then select **Chart these columns**.
- **Show** limits a chart to the first categories, and **Show the rest as "Other"** adds one category with the rest. A chart with more than 8 series shows the rest as the series "Other".
- **Use as** lets a chart use the column of the horizontal axis as a number, a date, or a category. For example, a year can be a category.
- **Save as new view** writes the chart settings to a file next to the query file, for example `revenue.view.json` for `revenue.sql`. You can commit the file to Git. Tabloxide writes the file only when you save or remove a view.
- **Save image…** saves the chart as a PNG image or an SVG image.
- A chart follows the four themes. In the High contrast theme, each series also has a pattern and its own line style. A screen reader gets a text about the chart, and the grid always has the values.
- The chart view has 12 more chart types. They are the bubble chart, the box plot, the heat map, the calendar heat map, the pie chart, and the funnel chart. They are also the tree map, the sunburst chart, the radar chart, the parallel coordinates, the Sankey diagram, and the candlestick chart. A chart type gives the settings its own names, for example **Source** and **Target** for a Sankey diagram.
- Each of these chart types has a largest chart, for example 5,000 circles for a bubble chart and 3 years for a calendar heat map. A note above the chart tells you when the chart shows only a part of the data.
- The suggested charts can also be a candlestick chart, a heat map, and a bubble chart.
- The view switch has the third view **Profile**. It has one row for each column of the result. The row shows the number of empty cells, the number of different values, the smallest and the largest value, and a small distribution.
- **Propose a chart** asks the AI assistant for the settings of a chart. The request sends your question, and the names and the types of the columns. It sends no rows. Tabloxide checks the answer against the columns before the chart changes.
- `docs/user/charts.md` describes the charts.

### AI connections

- **Connections › Manage AI connections…** opens the AI connections. An AI connection is one account of an AI service: a name, an API key, and the models that the assistant shows. You can have more than one connection.
- A new conversation uses the default connection and its default model. The API key of an earlier version becomes the connection **Claude**, with the model of the earlier preferences.
- The table of models shows the context size, the output size, the features, and the price of each model. The list of models comes from the service. Tabloxide keeps it for one day.
- **Test the connection** tests a new key before you store it. **Show new models automatically** adds a model when the service has it for the first time.
- The bar of the assistant panel has a model button. Its menu shows the models of each connection with the context size and the price. A selection applies to one conversation.
- The tab **AI assistant** of the preferences shows the default connection and opens the AI connections. It does not have the model list and the key field now.
- A request to an earlier model does not send a setting that the model refuses. Thus each model of the list can answer.

### Database connections

- **Connections › Manage connections…** opens the database connections in a dialog. The dialog has the same form as the AI connections: the list at the left side and the selected connection at the right side.
- The list shows the connections in groups by environment. Each connection has the mark of its database engine, its server or file, and the state of its last test. The engines are PostgreSQL, DuckDB, MongoDB, InfluxDB, and Neo4j. The mark **This tab** shows the connection of the current tab.
- The right side shows the form of the connection with its actions: **Use in the current tab**, **Test**, **Duplicate**, and **Delete**. The connection of the current tab also has **Disconnect the current tab** and **Read the schema again**.
- **Add a connection** shows the form for a new connection in the dialog. **Test all connections** tests each connection.
- The left tool strip does not have the button **Connections** now. The side view and the detail tab of a connection do not exist now.
- The AI connections show the mark of the AI service before each connection.
- The Schema view of a tab without a connection shows the select box **Select a connection**. Its menu is the connection menu of the title bar, and a selection connects the tab.
- A selection in a connection menu opens a tab if the editor has no tab.
- A connection can have tags, for example `reporting` or `customer-a`. The field **Tags** of the form adds a tag with Enter or a comma. The file `tabloxide.toml` keeps the tags.
- A filter field above the list finds connections by name, server, database, or tag. A button for each tag shows only the connections with that tag.
- The cards of the list are smaller. A status mark at the top right of each card shows the state of the last test. Its tooltip gives the state, for example "Connected · 17.2".

### InfluxDB 3

- The engine list has the connector **InfluxDB 3**. It connects to InfluxDB 3 with SQL. It does not connect to InfluxDB 1 or 2.
- A connection has a host, a port, one database, and a token. The form shows **Token** for the secret, and no user.
- The four TLS modes work as for PostgreSQL. **Verify full** verifies the certificate of the server.
- Statements run with the functions of a SQL engine: the check before a destructive statement, the history, the completion, the formatter, and the charts. A large result comes in pages, and you can cancel a statement.
- The schema view shows the tables of the database. The type of a column has its role: tag, field, or time. **Show rows** reads the newest rows.
- **Explain** and **Explain and measure** show the plan of a statement as steps. A hint marks a table that the statement reads for all times.
- The AI assistant knows that the SQL of InfluxDB only reads data, and it adds a condition on the time.
- The connector does not write data, and a connection reads one database.
- `docs/user/influxdb.md` describes the connection.

### MySQL

- The engine list has the connector **MySQL**. It connects to MySQL 8.0 and newer, and to MariaDB, with a user and a password. The four TLS modes work as for PostgreSQL. A local server can also use its Unix socket file.
- Tabloxide knows the SQL of MySQL: names in backticks, `#` comments, backslash escapes, routines with a body, and `DELIMITER` lines. The editor and the formatter use the MySQL dialect.
- A large result comes in pages, and **Cancel** stops a statement with `KILL QUERY`. The warnings of a statement are messages. A binary value shows as `0x…`.
- The schema view shows the databases, the tables, the views, the columns, the indexes, and the constraints.
- **Explain** and **Explain and measure** show the plan of MySQL as steps, with the costs, the rows, and the times. A hint marks a full scan of a large table.
- The grid changes, deletes, and adds the rows of a table with a primary key. A table of InnoDB commits in one transaction.
- `docs/user/mysql.md` describes the connection.

### SQL Server

- The engine list has the connector **SQL Server**. It connects to SQL Server 2016 and newer with a SQL Server login. The four TLS modes work as for PostgreSQL. A redirection of Azure SQL opens the new address.
- Tabloxide knows T-SQL: names in square brackets, and batches with variables or a routine up to a line with only `GO`. The editor and the formatter use the T-SQL dialect.
- A large result comes in pages, and **Cancel** stops a statement with the Attention signal of the protocol. The connection stays open.
- The schema view shows the schemas, the tables, the views, the columns, the indexes with `INCLUDE` columns, and the constraints.
- **Explain** shows the estimated plan, and **Explain and measure** the actual plan, as steps. Hints show missing indexes and the warnings of SQL Server.
- The grid changes, deletes, and adds the rows of a table with a primary key, in one transaction. A new row gets its identity value.
- `docs/user/sqlserver.md` describes the connection.

### SQL dialects

- Tabloxide reads the SQL of MySQL, SQL Server, and Oracle with the rules of each dialect. For example, a PL/SQL block runs up to a line with only `/`, and a T-SQL batch with variables runs up to a line with only `GO`.
- Tabloxide asks before a PL/SQL block or a T-SQL batch that can change or remove data, because it cannot check each statement in it.

### Neo4j and the graph view

- The engine list has the connector **Neo4j**. It connects to Neo4j 5 and newer with the Bolt protocol, with a user and a password, and with the four TLS modes.
- Tabloxide knows Cypher. A semicolon ends a statement, and Tabloxide asks you before a statement that deletes, drops, or changes data, or that reads a file. A statement with a password does not go into the history. The editor has the colours of Cypher, and a Cypher tab saves a `.cypher` file.
- A result with nodes, relationships, or paths opens in the new **Graph** view. Each label has its colour. You can drag the nodes, zoom, and select a node or a relationship to see its properties. The list **Nodes** selects a node with the keyboard. The graph shows a maximum of 500 nodes.
- The grid shows a node as Cypher writes it, for example `(:Person {name: "Ann"})`.
- A large result comes in pages, and **Cancel** stops a statement. The counters of a change and the warnings of Neo4j are messages of the statement.
- The schema view shows the node labels and the relationship types with their properties, indexes, constraints, and patterns.
- **Explain** and **Explain and measure** show the plan with the rows and the database hits of each step.
- The AI assistant writes Cypher and knows the words of a graph.
- `docs/user/neo4j.md` describes the connection.

### Maximize and hide each panel

- The side view, the editor, the results, and the assistant each have two buttons at the end of their header: **Maximize** and **Hide**.
- A maximized panel fills the window. The other panels keep their state, for example the undo history of the editor. **Restore the panels** shows the layout again.
- `Ctrl+Shift+M` maximizes the panel with the focus, and restores the layout. The View menu has the same command.
- The editor can hide now, when the results show in their own panel. The results then take its place. The View menu and the layout editor have the check box **Editor**.
- The editor and the results never hide both, so that the work area is never empty.
- A new start shows the layout, not the maximized panel.

### Edit rows in the grid

- You can change cells and delete rows in the result grid. Double-click a cell, or push F2 or Enter, to change it. **Set to NULL** in the menu of a cell sets NULL.
- Click the row numbers to select rows, then push Delete to mark them for a delete. Ctrl and Shift add rows to the selection.
- **Add a row**, or the Insert key, adds a new row at the end of the grid. A cell that you do not change gets the default value of its column. After the commit, the grid shows the row as the database stored it, for example with its new key.
- The changes stay in the grid until you select **Commit**. **Discard** cancels them, and **Show statements** shows the statements of the commit in the language of the database.
- A commit writes all changes in one transaction. Each statement must change exactly one row, else the transaction rolls back and no change is committed. A red mark shows the row of the change that failed.
- The confirmation rule of the environment applies to a commit. With "Before a destructive statement", Tabloxide asks before a commit that deletes rows.
- Changes are possible for PostgreSQL and DuckDB, for a statement that reads one table with a primary key. A line above the grid gives the cause when a result cannot change.
- MongoDB: the grid changes, deletes, and adds the documents of a `find()` result with `_id`. A changed field keeps its type. A replica set and a sharded cluster commit in one transaction. On a single server, the changes run one by one after a confirmation, and the changes before a failure stay.
- Neo4j: the grid changes, deletes, and adds the nodes of a `MATCH (p:Label) … RETURN p` result. The items of RETURN can also be properties such as `p.name` and `elementId(p)`. A changed property keeps its type. The JSON of a node cell changes its labels and properties. A commit is one transaction. A node with relationships cannot be deleted.
- MySQL: the grid changes, deletes, and adds the rows of a table with a primary key. A table of InnoDB commits in one transaction. A table without transactions, for example of MyISAM, gets the changes one by one after a confirmation.
- SQL Server: the grid changes, deletes, and adds the rows of a table with a primary key, in one transaction. An identity column and a computed column cannot change.
- InfluxDB 3: the grid adds rows to the result of `SELECT … FROM <measurement>`. InfluxDB 3 cannot change or delete points, so the grid cannot do it either. Each value must fit the type of its field. A row without a time gets the time of the commit. A commit writes all new rows or no row.

### Connections menu

- The **Connections** menu has three sections: **Database**, **AI**, and **Git**. Each section has one item, and the item opens the screen of its section.
- **Manage connections…** opens the database connections. **Manage AI connections…** opens the AI connections. **Show the Git view** shows the Git view.
- The menu does not list the actions of one connection now. The dialog of the database connections has them.
- The command palette has each command as before, and the shortcuts did not change.

### Run time and cancel

- The status line of each result starts with the run time of the statement. A statement that failed or that you cancelled also shows its time.
- During a run, the results show the time since the start, and a **Cancel** button. **Ctrl+.** also cancels the statement. On macOS, press **Cmd+.**.
- The time of a result with more rows than the first page now includes each later fetch. While rows are not loaded, the status says `so far`.
- On Linux, a click on the close button of the last editor tab now closes the tab.

### Messages of the database

- The result of a statement shows the messages that the database sent with it. For PostgreSQL, these are the notices and the warnings, for example the text of `RAISE NOTICE`, or the warning of a `COMMIT` without a transaction.
- For a MongoDB update, the result shows how many documents the filter matched, how many the update changed, and how many it inserted. This needs a MongoDB connector that is newer than 0.1.0.
- The result keeps a maximum of 200 messages for one statement.

### Execution plans of a connector

- Explain is now available for the engine of a connector, for example MongoDB, after the first connect. Before, the application said that the engine gives no execution plan.

### Workspace and connections

- A workspace is a folder with your SQL files. The file `tabloxide.toml` in that folder holds the connection definitions without passwords.
- You can add, edit, duplicate, delete, and test connections.
- PostgreSQL and DuckDB are built in. A DuckDB connection opens a database file, or a database in memory.
- Other engines come as connectors. MongoDB is the first connector, InfluxDB 3 is the second one, and Neo4j is the third one. See **Connectors and MongoDB**, **InfluxDB 3**, and **Neo4j and the graph view**.
- A password is in the credential store of the operating system, or it comes from an environment variable.
- A connection has an environment: development, staging, or production. The run controls show the environment.
- A connection can be read-only.

### Editor and results

- SQL editor with tabs for files and for text without a file. Each tab has its own database session.
- The editor completes keywords, and the schemas, tables, views, and columns of the connected database. `Ctrl+Space` opens the list.
- **Explain** and **Explain analyze** show the plan of a statement as a tree in the results pane. The view marks the costliest steps and the large differences between the expected and the actual rows. This works for PostgreSQL and DuckDB.
- The plan view explains each step in plain words, and shows all fields of the step in groups, each with its explanation. Hints tell about probable causes of a slow statement, for example a missing index, a sort on disk, or old statistics. For PostgreSQL, the plan also has the output columns and, with Explain analyze, the block reads of the cache and the disk.
- **Format** (`Shift+Alt+F`) formats the selection or all text in the SQL dialect of the connection. One undo step restores the text.
- Snippets: the editor offers built-in snippets and the snippets of the workspace. **Save as snippet** saves SQL in `.tabloxide/snippets/`, thus Git can track the snippets of a team.
- You can run the statement at the cursor, the selection, or all statements of a tab. You can cancel a run.
- The result grid reads the rows in pages. It renders only the visible rows and the visible columns.
- The grid has sort, column resize, column visibility, and copy of a cell or a row.
- You can export a result to a CSV file.
- An error shows its position in the editor.
- The application restores the window, the open tabs, and the pane sizes after a restart.
- A file tree shows the files of the workspace.
- The start screen can remove an entry from the list of recent workspaces. The folder does not change.

### History and schema

- The query history is a side view. It groups the runs by day, and has a search and a filter for the connection. You can set how many days the history stays.
- The history does not record the text of a statement that can contain a password.
- The schema view shows schemas, tables, views, and columns with their types. A nullable column shows as `text?`. The primary keys and the foreign keys have a mark.
- The detail of a table opens as a tab in the editor area. It shows the columns, the indexes, and the constraints, and the first 100 rows. **Query the rows** opens a query for the table in a new tab.

### Git

- Open, initialise, or clone a repository.
- The Git view has three modes: Changes, History, and Branches.
- Status, stage, unstage, discard, diff, and commit. Space stages or unstages the selected file. The commit box is at the bottom of the view.
- Create, switch, rename, and delete branches.
- Fetch, pull, and push with the progress of Git.
- The commit history of the current branch, grouped by day. A commit opens as a tab with its files and the diff of each file. A commit that is not pushed has a mark.
- A diff, a conflict, and a commit open as tabs in the editor area.
- A side-by-side view for merge conflicts. You can abort a merge.
- A dialog asks for a user name, a password, or a passphrase when Git or SSH needs one.
- The application updates the file tree, the open tabs, and the Git status after a different program changed files.

### AI assistant

- A side panel writes SQL for the schema of the connected database. Each SQL block of an answer has a button that inserts it into the editor. The application does not run it.
- The panel reads the execution plan of the statement at the cursor with `EXPLAIN`, and asks for an analysis with suggestions. On request, it uses `EXPLAIN ANALYZE` for a statement that reads data.
- The assistant uses the Claude API of Anthropic with your API key. The key is in the credential store of the operating system. The preferences select the model.
- A request sends the structure of the database, the conversation, and the plan text. It sends no rows, no passwords, and no connection settings.
- Each conversation is a session. Two or more sessions can run at the same time. The side view **Sessions** lists them with their state: running, waiting for you, done, stopped, or failed.
- A session can open in its own editor tab. The tab shows the steps of the last request, the conversation, the SQL of the last answer, and the context of the request. The SQL goes into a new tab, or into the last SQL tab. The application does not run it.
- The status bar shows the number of sessions that run.

### AI actions

- Each feature has AI actions. A sparkle icon marks them. The answer goes to the assistant panel.
- A query error: **Explain and fix**.
- The selection in the editor: **Change the selection with AI** (`Ctrl+I`) and **Explain the selection with AI** (`Ctrl+Shift+I`). A change shows as a diff in the editor. You accept or reject it.
- A table in the schema view: **Explain the table** and **Write a starter query**. The starter query opens in a new tab.
- Git: **Write the message with AI** puts a commit message into the commit box. **Explain the changes** explains a diff. **Propose a resolution** proposes a resolution for a file with a merge conflict.
- **Ask about these rows** sends rows of a result after a confirmation. The AI assistant tab of Preferences sets the number of rows (1 to 1000, default 100). A production connection never sends rows.
- Each request shows what it sent.
- The AI writes its text in Simplified Technical English (ASD-STE100): short sentences, the active voice, and one word for one thing.
- The AI gets a guide for the query language of the connection: SQL for PostgreSQL and DuckDB, the MongoDB shell for MongoDB. It shows the risk of each statement that it proposes.
- The application never runs SQL or a Git command from an answer.

### Git console

- The results pane has a **Git console** tab (`` Ctrl+` ``). It runs `git` commands that you type, in the root folder of the repository. It runs no shell.
- The console keeps the last 200 commands of each workspace. `Tab` completes commands, branches, remotes, tags, and files.
- The console asks before a command that removes work.
- **Explain the last output** sends the output to the AI.

### Connectors and MongoDB

- A connector is a separate program that adds a database engine. The connection form lists the official connectors.
- The application downloads a connector only after you select **Download**. It checks the size, the SHA-256 checksum, and the signature of the list of connectors. If a check fails, it keeps nothing.
- You can install a connector from a file. A file without the project signature shows a warning.
- The **Connectors** tab of Preferences shows each engine and its source, and can remove a connector.
- The MongoDB connector runs a subset of the MongoDB shell and JSON commands. The editor has the syntax of the MongoDB shell. The schema view shows the fields from a sample of 100 documents.
- `docs/connectors/build-a-connector.md` tells how to build a connector.

### Side views

- All side views (Files, Connections, Schema, Git, History, and Sessions) have the same parts: a header with one primary action and a menu, a filter, a list or a tree, and a status line.
- All side views have the same keys: the arrow keys, `Space` shows the detail, `Enter` opens, `Ctrl+Enter` does the second action, `F2` renames, `Delete` deletes after a confirmation, `F5` reads the data again, `Shift+F10` opens the context menu, and `Ctrl+F` or `/` goes to the filter. You can type the first letters of a name to go to it.
- A single click or `Space` opens the detail in a preview tab with an italic title. The next detail replaces it. A double click or `Enter` keeps the tab.
- `F6` moves the focus between the side view, the editor, the results, and the assistant.
- The Connections view groups the connections by environment, production first. Each connection shows the state of its last test.
- The status of an item has a shape and a colour: OK, busy, neutral, warning, and error.
- `docs/user/side-views.md` describes the views.

### Safety

- The application can ask before a run. The preferences have one rule for each environment: never, before a destructive statement, or before each run.
- A destructive statement is `DROP`, `TRUNCATE`, `ALTER`, and `DELETE` or `UPDATE` without `WHERE`. For DuckDB, it is also a statement that writes files or loads an extension.
- The application connects again after the server closed a connection.

### Navigation

- A scrollbar has its own space in each scroll area. Before, a scrollbar on Linux and macOS was on top of the content, and it could cover a control at the edge, for example the close button of the chart settings.
- A menu bar with the menus File, Connections, Git, View, and Help.
- The title bar shows the project, the connection of the active tab, and the Git branch. Each of them opens a menu to switch the project, the connection, or the branch.
- The connection menu groups the connections by environment, with a coloured mark for each environment and the engine of each connection. The branch menu shows the time of the last commit of each branch, and the remote branches. A remote branch switches to a new local branch that tracks it.
- The command palette (`Ctrl+K`, or Help › Search or run a command) finds commands, files, schema objects, and settings.
- `F1` and Help › Keyboard shortcuts show all keyboard shortcuts, with a search. The start screen has the same list.
- Tool strips on the two sides open the sidebar views and the assistant.
- The View menu shows or hides the sidebar, the assistant, the results, and the status bar. It puts the results below or beside the editor, and it has the layouts Standard and Simple.
- The status bar shows the connection, the server version, and the cursor position.
- Two new themes: neon and high contrast.
- A compact density makes the controls and the rows of the result grid smaller.
- The preferences have tabs. They show the themes as cards with a preview, and have the density and the layout.
- The layout editor makes, changes, renames, and deletes custom layouts. The results can be below the editor, beside it, or a tab in the editor. The assistant can be below the editor. The sidebar can be on the right.

### Keyboard and accessibility

- All primary functions operate with the keyboard. `README.md` lists the keys.
- The editor tabs, the file tree, the result grid, and the dialogs use the keyboard patterns of ARIA.
- The text colours of all themes have a contrast of 4.5:1 or more.
- The menus use the ARIA menu pattern, and the command palette uses the combobox pattern.

### Updates

- A release build can update itself. At the start, it asks the release page for a newer version. You can install the new version or select **Later**.
- The preferences can disable the check. **Check now** in the preferences checks immediately.
- The application installs an update only if the signature of the update file is correct.

### Known limits

- The installers have no code signature until the project has its certificates. macOS and Windows show a warning. `docs/user/install.md` gives the procedure.
- The application can update itself only when the release has update files. A release without the updater key has no update files.
- The macOS installer is for Apple silicon only.
- A person did not test the application with a screen reader.
- The download of connectors needs the signed list of connectors on tabloxide.org. Until the project publishes it, you can install a connector only from a file.
- The AI cannot read the plan of a MongoDB statement yet. This needs a new release of the MongoDB connector.
- The commit tab has no AI action and no line counts.

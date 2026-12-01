# Edit rows in the grid

This document tells you how to change cells, delete rows, and add rows in the result grid. It has these parts:

1. Which results you can change
2. Change a cell
3. Delete rows
4. Add rows
5. Commit or discard the changes
6. When a commit fails
7. Limits

## 1. Which results you can change

The connection must not have **Read-only**. The other rules are different for each engine. If you try to change a result that does not obey them, a line above the grid gives the cause.

### 1.1 PostgreSQL and DuckDB

You can change the rows of a result if all of these conditions are true:

- The statement reads one table: `SELECT <columns> FROM <table>`, with optional `WHERE`, `ORDER BY`, `LIMIT`, `OFFSET`, and `FETCH`. `TABLE <table>` is also correct. **Show rows** in the Schema view makes a statement of this type.
- Each column of the statement is a column of the table or `*`. A column cannot have an alias, and it cannot be an expression, for example `price * 2` or `count(*)`.
- The statement has no join, no second table, no `GROUP BY`, no `DISTINCT`, and no `UNION`.
- The table has a primary key, and the result has each column of the primary key.
- The table is not a temporary table.

```sql
-- You can change the rows of these results.
SELECT * FROM shop.orders WHERE status = 'open' ORDER BY id;
SELECT id, customer, total FROM orders LIMIT 100;

-- You cannot change the rows of these results.
SELECT o.id, c.name FROM orders o JOIN customer c ON c.id = o.customer_id;
SELECT status, count(*) FROM orders GROUP BY status;
```

### 1.2 MongoDB

You can change, delete, and add the documents of a result if these conditions are true:

- The statement is `find()` on one collection, with optional `sort()`, `skip()`, and `limit()`. An `aggregate()` result cannot change.
- The result has the field `_id`. A projection such as `{ _id: 0 }` makes the result read-only.

The field `_id` and the column **(more fields)** cannot change. A new document gets a new `_id` from MongoDB.

A changed field keeps its type. For example, `12` in a field of the type int stays an int, and `12` in a string field stays a string. Write a date as `2026-11-29T10:00:00Z` and an ObjectId as `ObjectId("…")`. A document or an array is JSON, as the grid shows it. A field that the document does not have gets the type that the MongoDB shell reads from the text. For example, `12` becomes a number and `Ann` becomes a string.

```javascript
// You can change the documents of these results.
db.orders.find({ status: "open" }).sort({ total: -1 }).limit(100)

// You cannot change the documents of these results.
db.orders.aggregate([{ $group: { _id: "$status", n: { $sum: 1 } } }])
db.orders.find({}, { _id: 0, customer: 1 })
```

A replica set and a sharded cluster commit the changes in one transaction. A single server has no transactions: see part 5.

### 1.3 Neo4j

You can change, delete, and add the nodes of a result if these conditions are true:

- The statement is `MATCH` with one node pattern and a variable, for example `(p:Person)`. It can have `WHERE`, `ORDER BY`, `SKIP`, and `LIMIT`. **Show rows** of a label in the Schema view makes a statement of this type.
- Each item of `RETURN` is the node `p`, a property such as `p.name`, or `elementId(p)`. An item can have an `AS` name.
- The result has the node or `elementId(p)`. Tabloxide finds each node by its element id.

The column `elementId(p)` cannot change. A result with relationships, paths, `WITH`, `DISTINCT`, or an aggregation such as `count(p)` cannot change.

A changed property keeps its type. For example, `12` in an integer property stays an integer, and `2026-11-29` in a date property stays a date. A property that the node does not have gets the type that JSON gives the text. For example, `12` becomes an integer, `"12"` becomes a string, and `Ann` becomes a string. NULL deletes the property.

The cell of a node shows its JSON: `{"id": …, "labels": […], "properties": {…}}`. Change the labels or the properties in the JSON to change them on the node. If you delete a property from the JSON, the commit deletes the property of the node. The id cannot change. In a new row, the cell of the node can also be a JSON object of properties, for example `{"name": "Ann"}`.

A new node gets the labels of the pattern. A delete fails if the node has relationships. Delete the relationships first, or use `DETACH DELETE` in a statement.

```cypher
// You can change the nodes of these results.
MATCH (p:Person) RETURN p LIMIT 100
MATCH (p:Person) WHERE p.born > 1900 RETURN elementId(p), p.name, p.born ORDER BY p.name

// You cannot change the nodes of these results.
MATCH (a:Person)-[r:KNOWS]->(b) RETURN a, r, b
MATCH (p:Person) RETURN p.name, count(*)
```

Neo4j commits the changes in one transaction.

### 1.4 InfluxDB 3

InfluxDB 3 cannot change or delete a point. Thus you can only add rows to a result. These conditions must be true:

- The statement reads one measurement: `SELECT <columns> FROM <measurement>`, with optional `WHERE`, `ORDER BY`, `LIMIT`, and `OFFSET`. **Show rows** in the Schema view makes a statement of this type.
- Each column of the result is a column of the measurement, without an alias or an expression.
- The result has at least one field column.

A new row must have a value in at least one field. Each value must fit the type of its field: an integer, an unsigned integer, a number, `true` or `false`, or a string. A tag without a value is not in the new point.

Write the time as `2026-11-29T10:00:00Z`. A new row without a time gets the time of the commit. If a new row has the same tags and the same time as a point in the measurement, InfluxDB writes its fields into that point.

```sql
-- You can add rows to these results.
SELECT * FROM home ORDER BY time DESC LIMIT 100;
SELECT time, room, temp FROM home WHERE room = 'Kitchen';

-- You cannot add rows to these results.
SELECT room, avg(temp) FROM home GROUP BY room;
SELECT temp * 2 AS double_temp FROM home;
```

InfluxDB writes all new rows of a commit or no new row.

### 1.5 MySQL

The rules are those of PostgreSQL, with these differences:

- Put a name in backticks, not in double quotes.
- A table of InnoDB commits in one transaction. A table of MyISAM or of a different engine without transactions gets a commit that runs the changes one by one, after a confirmation. The changes before a failure stay.
- A view cannot change.
- Enter a binary value as `0x` and hexadecimal digits, for example `0xBEEF`, and a `BIT` value as `b'101'` or a number. Columns of the types geometry and vector, and generated columns, cannot change.
- A new row without its key gets the `AUTO_INCREMENT` value that MySQL gives it.

### 1.6 SQL Server

The rules are those of PostgreSQL, with these differences:

- Put a name in square brackets. `SELECT TOP (n)` is permitted.
- A commit is one transaction.
- An identity column and a computed column cannot change. A new row gets its identity value from SQL Server.
- Enter a binary value as `0x` and hexadecimal digits. Columns of the types `geography`, `geometry`, `hierarchyid`, `sql_variant`, and `rowversion` cannot change.
- A view and a temporary table cannot change.

## 2. Change a cell

1. Double-click the cell. You can also select the cell and push **F2** or **Enter**.
2. Type the new value. **Shift+Enter** adds a line.
3. Push **Enter** to keep the value. **Tab** keeps the value and goes to the next cell. **Esc** cancels the change.

The grid shows a changed cell with a coloured background. To undo the change of one cell, open the menu of the cell with a right-click or the menu key. Then select **Undo the change of the cell**.

To set a cell to NULL, select **Set to NULL** in the menu of the cell. An empty value is an empty text, not NULL.

Type the value as the grid shows it. The database converts the text to the type of the column, for example `2026-11-28` for a date or `{"a": 1}` for JSON.

## 3. Delete rows

1. Select the rows. Click a row number to select one row. Hold **Ctrl** and click to add a row. Hold **Shift** and click to add a range of rows.
2. Push **Delete**, or select **Delete the rows** above the grid.

Without a row selection, **Delete** marks the row of the selected cell. The grid shows a deleted row with a line through its values. Push **Delete** again, or select **Restore the rows**, to clear the mark.

## 4. Add rows

1. Select **Add a row** above the grid, or push **Insert**. A new row shows at the end of the grid. Its row number is **New**.
2. Change the cells of the new row as in part 2.

A cell that you do not change shows **DEFAULT**. The database gives it the default value of its column, for example the next number of a serial key. A column without a default value gets NULL. To give a changed cell its default value again, select **Use the default value** in the menu of the cell.

To cancel a new row, select it and push **Delete**. A new row does not change the database until you commit it.

## 5. Commit or discard the changes

The changes stay in the grid until you commit them. A bar above the grid shows the number of changed rows, deleted rows, and new rows.

| Action | Function |
| --- | --- |
| Commit | Writes all changes to the database in one transaction. |
| Discard | Cancels all changes in the grid. The database does not change. |
| Show statements | Shows the statements of the commit in the language of the database, for example SQL or Cypher. It does not run them. |

The confirmation rule of the environment applies to a commit:

| Rule | Before a commit |
| --- | --- |
| Never | Tabloxide does not ask. |
| Before a destructive statement | Tabloxide asks if the commit deletes rows. |
| Before each run | Tabloxide asks before each commit. |

When Tabloxide asks, the dialog shows the statements of the commit.

Some connections have no transaction for the changes, for example a single MongoDB server. Then the changes run one by one and stop at the first failure. The changes before the failure stay in the database, and the grid shows them as committed. The other changes stay in the grid. Tabloxide always asks before such a commit.

After the commit, the grid shows each changed row as the database returned it. For example, the value `21.5` in a `numeric(10, 2)` column shows as `21.50`. A deleted row leaves the grid. A new row shows at the end of the grid with the values that the database stored, for example its new key.

A new run cancels the changes that you did not commit.

## 6. When a commit fails

Each statement of a commit must change exactly one row. If a statement fails, or if it changes no row or more than one row, Tabloxide rolls back the transaction. Then no change is committed, and the changes stay in the grid. A red mark at the row number shows the row of the change that failed.

| Message | Cause and solution |
| --- | --- |
| "The row is not in the table now. …" | A different session deleted the row, or it changed the primary key of the row. Run the statement again to see the rows as they are now. |
| "The tab has an open transaction. …" | You ran `BEGIN` in this tab. Run `COMMIT` or `ROLLBACK`, then commit the changes again. Tabloxide does not end or change your transaction. |
| An error of the database, for example "invalid input syntax for type integer" | The new value does not fit the type of the column. Correct the value, then commit again. |

## 7. Limits

- A commit finds a row by its primary key only. If a different session changed other columns of the row after your run, the commit writes your values over its values.
- In a result that is not complete, you can change only the loaded rows. The first change closes the result, and the grid loads no more rows.
- The check of a result finds the table as the database finds it. In DuckDB, the case of the letters of a name is not important.
- In DuckDB, a column of the type BLOB, MAP, or UNION cannot change. The grid shows these values in a form that DuckDB does not read back.
- While a commit runs, you cannot change cells or run statements in the tab.
- In Neo4j, a property of the type point or byte array cannot change. A relationship cannot change in the grid.
- In InfluxDB 3, you can only add rows. **Show statements** shows the new points in the line protocol of InfluxDB, one line for each point.

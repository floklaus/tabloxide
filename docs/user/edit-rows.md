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

You can change the rows of a result if all of these conditions are true:

- The engine is PostgreSQL or DuckDB.
- The connection does not have **Read-only**.
- The statement reads one table: `SELECT <columns> FROM <table>`, with optional `WHERE`, `ORDER BY`, `LIMIT`, `OFFSET`, and `FETCH`. `TABLE <table>` is also correct. **Show rows** in the Schema view makes a statement of this type.
- Each column of the statement is a column of the table or `*`. A column cannot have an alias, and it cannot be an expression, for example `price * 2` or `count(*)`.
- The statement has no join, no second table, no `GROUP BY`, no `DISTINCT`, and no `UNION`.
- The table has a primary key, and the result has each column of the primary key.
- The table is not a temporary table.

If you try to change a result that does not obey these rules, a line above the grid gives the cause.

```sql
-- You can change the rows of these results.
SELECT * FROM shop.orders WHERE status = 'open' ORDER BY id;
SELECT id, customer, total FROM orders LIMIT 100;

-- You cannot change the rows of these results.
SELECT o.id, c.name FROM orders o JOIN customer c ON c.id = o.customer_id;
SELECT status, count(*) FROM orders GROUP BY status;
```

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
| Show SQL | Shows the statements of the commit. It does not run them. |

The confirmation rule of the environment applies to a commit:

| Rule | Before a commit |
| --- | --- |
| Never | Tabloxide does not ask. |
| Before a destructive statement | Tabloxide asks if the commit deletes rows. |
| Before each run | Tabloxide asks before each commit. |

When Tabloxide asks, the dialog shows the statements of the commit.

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
- MongoDB, InfluxDB, and Neo4j do not have changes in the grid.

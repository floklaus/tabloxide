# SQL Server

This document tells you how to use Tabloxide with Microsoft SQL Server. It has these parts:

1. What you need
2. Add a connection
3. Write statements
4. The schema view
5. Execution plans
6. Change rows in the grid
7. Limits
8. Problems

## 1. What you need

- **SQL Server 2016 or later.** The connector is tested with SQL Server 2022. Azure SQL Database and Azure SQL Managed Instance use the same protocol, but they are not tested.
- **The SQL Server connector.** SQL Server is not built into Tabloxide. The connection form downloads the connector when you select **SQL Server (download)** as the database engine.
- **A SQL Server login and its password.** The connector does not do Windows authentication or Microsoft Entra ID authentication.

## 2. Add a connection

1. Select **Connections › Manage connections…**, then **Add a connection**.
2. Select the database engine **SQL Server**.
3. Enter these values:

| Field | Value |
| --- | --- |
| Host | The name or the address of the server. A named instance (`host\instance`) is not possible. Use the port of the instance. |
| Port | 1433, the default port of SQL Server. |
| Database (optional) | The database of the connection. Empty means the default database of the login. |
| User | The SQL Server login. |
| Password | The password. Tabloxide keeps it in the credential store of the operating system. |
| TLS mode | Refer to the table below. |

4. Select **Test connection**. The result shows the product and the version, for example "SQL Server 2022 16.0.4325.4".
5. Select **Save**.

| TLS mode | Use it for |
| --- | --- |
| Disable | A server without TLS on a network that you trust. |
| Prefer | A server that can have TLS. The connection uses TLS if the server has it. It does not verify the certificate. |
| Require | A server with a certificate that your computer does not trust. It does not verify the certificate. SQL Server makes such a certificate when it starts. |
| Verify full | Azure SQL, and each server on a network that you do not control. It verifies the certificate and the host name. |

**Disable** and **Prefer** can send the data without encryption. SQL Server always encrypts the password.

## 3. Write statements

Tabloxide reads T-SQL, the SQL of SQL Server:

- Put a name with a space, a special character, or a reserved word in square brackets, for example `[order]`.
- A semicolon ends a statement. Tabloxide runs each statement separately.
- Each statement commits at once. For a transaction, write `BEGIN TRANSACTION`, the statements, and `COMMIT` or `ROLLBACK`.

### Batches and GO

A variable lives for one batch. Thus Tabloxide keeps these statements together as one batch, up to a line with only `GO` or to the end of the text:

- a batch that starts with `DECLARE`, `IF`, `WHILE`, or `BEGIN … END`,
- `CREATE`, `ALTER`, or `CREATE OR ALTER` of a procedure, a function, or a trigger.

```sql
DECLARE @limit int = 10;
SELECT TOP (@limit) * FROM dbo.orders ORDER BY ordered DESC;
GO

CREATE OR ALTER PROCEDURE dbo.customer_orders @customer int AS
BEGIN
  SET NOCOUNT ON;
  SELECT * FROM dbo.orders WHERE customer_id = @customer;
END;
GO
```

Tabloxide asks before a batch that contains `DELETE`, `UPDATE`, `DROP`, `TRUNCATE`, or `ALTER`, because it does not read each statement in the batch.

### Results

- A binary value shows as `0x` and hexadecimal digits. A `bit` value shows as `1` or `0`. A `uniqueidentifier` shows in capital letters.
- A batch with more than one result shows the first result. A message tells you about the other results. The other statements of the batch run.
- A statement without rows shows the number of rows that it changed.

## 4. The schema view

- The schemas are those of the database of the connection. Your schemas come first. The schemas `sys`, `INFORMATION_SCHEMA`, `guest`, and the schemas of the fixed database roles come last.
- A column type has `identity` or `computed` after it, if this applies.
- The detail of a table shows the primary key, the indexes with their `INCLUDE` columns, the foreign keys, the unique keys, and the `CHECK` constraints.
- **Show rows** reads the first rows of a table with `TOP`.

## 5. Execution plans

**Explain** shows the estimated plan of the statement at the cursor with `SET SHOWPLAN_XML ON`. The statement does not run. **Explain and measure** runs the statement with `SET STATISTICS XML ON` and shows the actual plan, with the rows, the executions, and the time of each step.

- The cost of SQL Server is in its own units. The cost of a step in the plan view does not include its child steps.
- A hint shows each index that SQL Server reports as missing, with its `CREATE INDEX` statement.
- A hint shows each warning of a step, for example a sort that spills to tempdb.

## 6. Change rows in the grid

The grid can change, delete, and add rows of the result of a simple `SELECT` from one table with a primary key. `TOP` is permitted. Refer to `edit-rows.md` for the steps.

- A commit is one transaction. If a change fails, SQL Server undoes all changes of the commit.
- An identity column and a computed column cannot change. A new row gets its identity value from SQL Server.
- Enter a binary value as `0x` and hexadecimal digits, for example `0xBEEF`.
- Columns of the types `geography`, `geometry`, `hierarchyid`, `sql_variant`, and `rowversion` cannot change.
- A view and a temporary table cannot change.

## 7. Limits

- The connector has no extra parameters.
- `PRINT` and `RAISERROR` with a low severity give no message in Tabloxide. The driver does not pass these messages on.
- The query timeout of a connection is the limit for the start of a result. It does not stop a result that you read page after page.
- A cancel and the query timeout send the Attention signal of the protocol. SQL Server then stops the batch, and the connection stays open.
- A read-only connection runs only `SELECT` and `WITH` statements without `INTO`, `INSERT`, `UPDATE`, `DELETE`, `MERGE`, or `EXEC`. SQL Server has no read-only session. Thus use a login with read rights only for the best protection.

## 8. Problems

| Message | Cause and solution |
| --- | --- |
| "Login failed for user …" | The login or the password is wrong, or the server does not accept SQL Server logins (mixed mode is off). |
| "The server has no database …, or the login cannot open it." | The database name is wrong, or the login has no user in that database. |
| A TLS error with **Verify full** | Your computer does not trust the certificate of the server. Add its certificate authority to the operating system, or use **Require** on a network that you trust. |
| "A named instance … needs the SQL Server Browser" | Enter the host and the port of the instance. The configuration manager of SQL Server shows the port. |
| "The server did not answer as SQL Server does." | The port is not the port of SQL Server. |

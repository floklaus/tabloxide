# MySQL

This document tells you how to use Tabloxide with MySQL and MariaDB. It has these parts:

1. What you need
2. Add a connection
3. Write statements
4. The schema view
5. Execution plans
6. Change rows in the grid
7. Limits
8. Problems

## 1. What you need

- **MySQL 8.0 or later.** The connector is tested with MySQL 8.4. MariaDB uses the same protocol. Statements, the schema view, and the grid work with MariaDB, but MariaDB is not tested.
- **The MySQL connector.** MySQL is not built into Tabloxide. The connection form downloads the connector when you select **MySQL (download)** as the database engine.
- **A user and a password.** The user needs the permission to read the tables that you open.

## 2. Add a connection

1. Select **Connections › Manage connections…**, then **Add a connection**.
2. Select the database engine **MySQL**.
3. Enter these values:

| Field | Value |
| --- | --- |
| Host | The name or the address of the server. |
| Port | 3306, the default port of MySQL and MariaDB. |
| Database (optional) | The database that the statements use when they name no database. Empty means no database: then each statement must name its database, for example `shop.item`. |
| User | The user name. |
| Password | The password. Tabloxide keeps it in the credential store of the operating system. |
| TLS mode | Refer to the table below. |

4. Select **Test connection**. The result shows the product and the version, for example "MySQL 8.4.3" or "MariaDB 11.4.2".
5. Select **Save**.

| TLS mode | Use it for |
| --- | --- |
| Disable | A server without TLS, for example a local server. |
| Prefer | A server that can have TLS. The connection uses TLS if the server has it. It does not verify the certificate. |
| Require | A server with TLS and a certificate that your computer does not trust. It does not verify the certificate. MySQL makes such a certificate when it starts for the first time. |
| Verify full | A server on a network that you do not control. It verifies the certificate and the host name. |

**Disable** and **Prefer** can send the password without encryption. Use them only on a network that you trust.

**Advanced settings › Socket file** connects through the Unix socket of a local server, for example `/run/mysqld/mysqld.sock`. When it has a value, the host is ignored.

## 3. Write statements

Tabloxide reads the SQL of MySQL:

- Put a name with a space, a special character, or a reserved word in backticks, for example `` `order` ``. A double quote makes a string.
- `#` starts a comment, as `--` does. `--` needs a space after it.
- A backslash in a string escapes the next character, for example `'it\'s'`.
- Each statement commits at once (autocommit). For a transaction, write `START TRANSACTION`, the statements, and `COMMIT` or `ROLLBACK`.

### Routines and triggers

A routine with a body has semicolons in it. Tabloxide keeps it as one statement:

```sql
CREATE PROCEDURE add_item(IN item_name VARCHAR(20))
BEGIN
  IF item_name <> '' THEN
    INSERT INTO item (name) VALUES (item_name);
  END IF;
END;
```

Tabloxide also reads `DELIMITER` lines, as the `mysql` command line tool does. Thus you can run a script that you wrote for that tool:

```sql
DELIMITER //
CREATE TRIGGER item_name BEFORE INSERT ON item FOR EACH ROW
BEGIN
  SET NEW.name = TRIM(NEW.name);
END//
DELIMITER ;
```

### Results

- A binary value shows as `0x` and hexadecimal digits, for example `0xDEADBEEF`. A `BIT` value shows as `b'101'`.
- `CALL` of a procedure with more than one result shows the first result. A message tells you about the other results.
- The warnings of a statement show as messages below the result, for example `Warning 1292: Truncated incorrect INTEGER value`.

## 4. The schema view

- A schema is a database. Your databases come first. The databases `mysql`, `information_schema`, `performance_schema`, and `sys` of the server come last.
- A column of type `auto_increment` has that word after its type.
- The detail of a table shows the primary key, the indexes, the foreign keys, the unique keys, and the `CHECK` constraints.
- **Show rows** reads the first rows of a table with `LIMIT`.

## 5. Execution plans

**Explain** shows the plan of the statement at the cursor with `EXPLAIN FORMAT=TREE`. **Explain and measure** runs the statement with `EXPLAIN ANALYZE` and shows the rows, the loops, and the time of each step.

- The cost of MySQL is in its own units. The cost of a step in the plan view does not include its child steps.
- The hint **Full scan** marks a scan of a table with many rows.
- MariaDB has a different plan syntax. Its plans show only as text, in the **Original** view.

## 6. Change rows in the grid

The grid can change, delete, and add rows of the result of a simple `SELECT` from one table with a primary key. Refer to `edit-rows.md` for the steps.

- A commit is one transaction for a table of InnoDB. If a change fails, MySQL undoes all changes of the commit.
- A table of MyISAM or of a different engine without transactions gets a commit that runs the changes one by one. Tabloxide asks before the commit. The changes before a failure stay.
- A new row without its key gets the `AUTO_INCREMENT` value that MySQL gives it.
- Enter a binary value as `0x` and hexadecimal digits, and a `BIT` value as `b'101'` or a number.
- Columns of the types geometry and vector, and generated columns, cannot change.

## 7. Limits

- The connector has no extra parameters.
- The query timeout of a connection is the limit for the start of a result. It does not stop a result that you read page after page.
- A cancel and the query timeout open a second connection to the server for `KILL QUERY`. A user that the server limits to one connection cannot cancel.
- `SELECT SLEEP(10)` ends with the result 1 after a cancel, not with an error. This is how MySQL stops `SLEEP`.
- A read-only connection runs only statements that read: `SELECT`, `WITH`, `SHOW`, `EXPLAIN`, `DESCRIBE`, `VALUES`, `TABLE`, `USE`, and `HELP`. The server also refuses each change in the session.

## 8. Problems

| Message | Cause and solution |
| --- | --- |
| "Access denied for user …" | The user or the password is not correct, or the user cannot connect from your computer. |
| "The server has no database …" | The database name is not correct. On Linux, names are case-sensitive. |
| "The server does not accept TLS." | The TLS mode is **Require** or **Verify full**, and the server has no TLS. Select **Prefer** or **Disable** on a network that you trust. |
| A TLS error with **Verify full** | Your computer does not trust the certificate of the server. For a server with its own certificate, add its certificate authority to the operating system, or use **Require** on a network that you trust. |
| "The server uses the authentication method …" | The server uses a method that the connector does not know, for example a plugin of a company. Ask the administrator for a user with `caching_sha2_password` or `mysql_native_password`. |
| "The statement could not be stopped" | The second connection for `KILL QUERY` did not open. A probable cause is the connection limit of the user. |

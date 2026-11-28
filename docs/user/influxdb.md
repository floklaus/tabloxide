# InfluxDB 3

This document tells you how to use Tabloxide with InfluxDB 3. It has these parts:

1. What you need
2. Add a connection
3. Write statements
4. The schema view
5. Execution plans
6. Limits
7. Problems

## 1. What you need

- **InfluxDB 3.** The connector works with InfluxDB 3 Core. InfluxDB 3 Enterprise and the cloud products of InfluxDB 3 have the same query interface, but they are not tested.
- **Not InfluxDB 1 or 2.** These versions have other query languages (InfluxQL and Flux). The connector does not connect to them.
- **The InfluxDB connector.** InfluxDB is not built into Tabloxide. The connection form downloads the connector when you select **InfluxDB 3 (download)** as the database engine.
- **A token**, if the server uses tokens. The token must have the permission to read the database.

## 2. Add a connection

1. Select **Connections › Manage connections…**, then **Add a connection**.
2. Select the database engine **InfluxDB 3**.
3. Enter these values:

| Field | Value |
| --- | --- |
| Host | The name or the address of the server, without `http://`. |
| Port | 8181 for InfluxDB 3 Core and Enterprise. 443 for a cloud product. |
| Database | The name of one database. A connection reads one database. |
| TLS mode | Refer to the table below. |
| Token | The token. Tabloxide keeps it in the credential store of the operating system. Select **No token** as the token source for a server without tokens. |

4. Select **Test connection**. The result shows the product and the version, for example "InfluxDB 3 Core 3.12.3".
5. Select **Save**.

| TLS mode | Use it for |
| --- | --- |
| Disable | A server without TLS, for example a local server. |
| Prefer | A server that can have TLS. The connection uses TLS if the server has it. It does not verify the certificate. |
| Require | A server with TLS and a certificate that your computer does not trust. It does not verify the certificate. |
| Verify full | A cloud product, and each server on a network that you do not control. It verifies the certificate and the host name. |

**Disable** and **Prefer** can send the token without encryption. Use them only on a network that you trust.

## 3. Write statements

InfluxDB 3 uses SQL. A table is a measurement. Each table has the column `time`, tag columns, and field columns.

```sql
SELECT room, avg(temp) AS temp
FROM home
WHERE time >= now() - INTERVAL '1 hour'
GROUP BY room
ORDER BY room;
```

- **Give each statement a condition on `time`.** A statement without one reads all data of the table. This can be slow, and the server can refuse it.
- **Group by time intervals** with `date_bin`, for example `date_bin(INTERVAL '5 minutes', time)`.
- **Put a name with capital letters in double quotes**, for example `"Temperature"`. Without the quotes, InfluxDB reads the name in lower case.
- **SQL only reads data.** InfluxDB refuses `INSERT`, `UPDATE`, `DELETE`, and `CREATE TABLE`. Write data with the tools of InfluxDB.

A result with a time column and number columns gets a line chart in the **Chart** view. The times are in UTC.

## 4. The schema view

- The schema `iox` has your tables. The schemas `system` and `information_schema` have the tables of InfluxDB.
- The type of a column has its role: `tag`, `field`, or `time`. For example, `Dictionary(Int32, Utf8), tag` is a tag.
- The key mark shows the tags and the time. Together they identify a row.
- **Show rows** reads the newest rows of a table.

## 5. Execution plans

**Explain** shows the plan of the statement at the cursor. **Explain and measure** runs the statement and shows the rows and the time of each step.

- A plan of InfluxDB has no costs and no row estimates.
- The time of a step is the processor time of all its partitions. Thus the sum of the steps can be more than the time that you waited.
- The hint **No time range** marks a table that the statement reads for all times.

## 6. Limits

- A connection reads one database. For a second database, add a second connection.
- The connector does not write data.
- The connector has no extra parameters.
- The query timeout of a connection is the limit for the start of a result. It does not stop a result that you read page after page.
- A statement with a line break in a text value has a plan only as text, in the **Original** view.
- A script with two statements runs them one after the other. InfluxDB has no transactions.

## 7. Problems

| Message | Cause and solution |
| --- | --- |
| "The server did not answer as InfluxDB 3 does." | The server is InfluxDB 1 or 2, or the port is not the port of InfluxDB. |
| "The server refused the token." | The token is not correct, or it cannot read the database. A server with tokens also refuses a connection without a token. |
| "The server has no database …" | The database name is not correct. Names are case-sensitive. |
| A TLS error with **Verify full** | Your computer does not trust the certificate of the server. For a server with its own certificate, add its certificate authority to the operating system, or use **Require** on a network that you trust. |
| "table … not found" | The table is not in this database. A name with capital letters needs double quotes. |
| A statement without a time condition fails | A probable cause is that it reads too many files. Add a condition on `time`. |

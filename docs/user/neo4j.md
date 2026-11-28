# Neo4j

This document tells you how to use Tabloxide with Neo4j. It has these parts:

1. What you need
2. Add a connection
3. Write Cypher
4. The graph view
5. The schema view
6. Execution plans
7. Limits
8. Problems

## 1. What you need

- **Neo4j 5 or newer.** The connector speaks Bolt 5, the protocol of Neo4j 5 and of the newer versions. It does not connect to Neo4j 4.
- **The Neo4j connector.** Neo4j is not built into Tabloxide. The connection form downloads the connector when you select **Neo4j (download)** as the database engine.
- **A user and a password**, if the server uses authentication.

## 2. Add a connection

1. Select **Connections › Manage connections…**, then **Add a connection**.
2. Select the database engine **Neo4j**. The form fills in the port 7687, the database `neo4j`, and the user `neo4j`.
3. Enter these values:

| Field | Value |
| --- | --- |
| Host | The name or the address of the server, without `bolt://` or `neo4j://`. |
| Port | 7687, the port of the Bolt protocol. Not 7474, which is the port of the browser. |
| Database | The database of the connection. Each server has the database `neo4j`. |
| User | The user, for example `neo4j`. Leave it empty for a server without authentication. |
| TLS mode | Refer to the table below. |
| Password | The password. Tabloxide keeps it in the credential store of the operating system. |

4. Select **Test connection**. The result shows the version and the edition, for example "Neo4j 5.26.0 Community".
5. Select **Save**.

| TLS mode | Use it for |
| --- | --- |
| Disable | A server without TLS, for example a local server. |
| Prefer | A server that can have TLS. The connection uses TLS if the TLS connection opens. It does not verify the certificate. |
| Require | A server with TLS and a certificate that your computer does not trust. It does not verify the certificate. |
| Verify full | Neo4j Aura, and each server on a network that you do not control. It verifies the certificate and the host name. |

**Disable** and **Prefer** can send the password without encryption. Use them only on a network that you trust.

## 3. Write Cypher

Tabloxide knows Cypher. Thus a Neo4j tab has the functions of a SQL tab:

- A semicolon ends a statement. **Run** runs the statement at the cursor, and **Run all** runs each statement.
- Tabloxide asks you before it runs a statement that deletes, drops, or changes data without a condition. Examples are `MATCH (n) DETACH DELETE n`, `DROP INDEX …`, `LOAD CSV …`, and a procedure that Tabloxide does not know.
- A statement with the word `PASSWORD` does not go into the history.
- A large result comes in pages, and **Cancel** stops a statement.
- **Save as** writes a `.cypher` file.

```cypher
MATCH (p:Person)-[r:ACTED_IN]->(m:Movie)
WHERE m.released >= 2000
RETURN p, r, m
LIMIT 50;
```

Each statement is a transaction of its own. A statement that fails changes nothing.

Tabloxide does not parse Cypher. Thus a variable with the name of a keyword, for example `MATCH (delete:Person)`, also makes Tabloxide ask you.

## 4. The graph view

A result with nodes, relationships, or paths opens in the **Graph** view. **Grid** shows the same rows as a table.

- Each label has its colour. The line above the graph gives each label and each relationship type with its number.
- Drag a node to move it. Scroll to zoom, and drag the background to move the graph.
- **Force** places connected nodes near to each other. **Circle** places the nodes on a circle.
- Select a node in the graph, or in the list **Nodes**, to see its labels, its properties, and its number of relationships. Select a relationship to see its type, its ends, and its properties.
- The list **Nodes** is the path to each node with the keyboard.
- The graph shows a maximum of 500 nodes and 2,000 relationships. A line above the graph tells you when it shows only a part.
- A column of the type `LIST`, for example `RETURN nodes(p)`, does not open the graph view. Return the path or the nodes as columns, for example `RETURN p`.
- A relationship whose nodes are not in the result has nodes without labels at its ends. Return the nodes too, for example `RETURN a, r, b`, to see them.

In the grid, a node shows as Cypher writes it, for example `(:Person {name: "Ann", born: 1964})`. **Copy cell** and **Export CSV** give the node as JSON.

## 5. The schema view

- The schema `nodes` has a table for each node label. The schema `relationships` has a table for each relationship type.
- The columns of a label or a type are its properties. They come from a sample of 100 nodes or relationships. Thus a label can have more properties.
- A key mark shows a property of a node key.
- The detail of a relationship type has its patterns, for example `(:Person)-[:ACTED_IN]->(:Movie)`.
- **Show rows** of a label reads its first nodes. **Show rows** of a type reads its first relationships with their nodes.

## 6. Execution plans

**Explain** shows the plan of the statement at the cursor. **Explain and measure** runs the statement with `PROFILE` and shows the rows and the database hits of each step.

- A database hit is one unit of work of the storage, for example the read of a node or of a property. The plan marks the steps with the most database hits.
- The plan has no times. Neo4j Community gives no time for each step.
- The **Original** view shows the table of the plan as Neo4j writes it.
- Hints mark a read of all nodes, patterns without a connection, and a filter on a property without an index.

## 7. Limits

- A connection uses one server. The connector does not route to the members of a cluster. Neo4j Aura works, because it routes on the server.
- Each statement is a transaction of its own. A script cannot have a transaction over more than one statement.
- A time with a named time zone, for example `datetime({timezone: 'Europe/Berlin'})`, shows in UTC with the name of the zone.
- The connector has no extra parameters.

## 8. Problems

| Message | Cause and solution |
| --- | --- |
| "The server does not support Bolt 5." | The server is Neo4j 4 or older, or the port is not the Bolt port. Use the port 7687. |
| "The client is unauthorized due to authentication failure." | The user or the password is not correct. |
| "The server has no database …" | The database name is not correct. |
| A TLS error with **Verify full** | Your computer does not trust the certificate of the server. For a server with its own certificate, add its certificate authority to the operating system, or use **Require** on a network that you trust. |
| "The connection is read-only." | The connection has **Read-only**. The server refuses each statement that writes. |
| "The label `…` does not exist." | A warning of Neo4j: no node has this label. Labels are case-sensitive, thus look at the letters of the label. |

import { onlyCodeBlock } from '../assistant/answerSegments'
import {
  runAiAction,
  type ActionRequest,
  type SessionStore,
} from '../assistant/assistantStore'
import type { QueryLanguage_Serialize as QueryLanguage } from '../bindings'
import { connectionLanguage } from '../engines/engineStore'
import { requestRun } from '../query/runConfirm'
import { sqlTabForTools, useTabsStore } from '../tabs/tabsStore'

type Relation = { schema: string; name: string }

/** The request of "Explain the table". The backend reads the structure. */
export function explainTableRequest({ schema, name }: Relation): ActionRequest {
  return {
    task: 'explain-table',
    text: `Explain the table ${schema}.${name}.`,
    context: { type: 'relation', schema, name },
  }
}

/** The request of "Write a starter query". */
export function starterQueryRequest({ schema, name }: Relation): ActionRequest {
  return {
    task: 'starter-query',
    text: `Write a starter query for ${schema}.${name}.`,
    context: { type: 'relation', schema, name },
  }
}

/**
 * Opens a new tab with the query of the answer. The tab has the connection of the
 * SQL tab. The application does not run the query. An answer without exactly one
 * code block opens no tab. The answer stays in the panel.
 */
export function openStarterQuery(
  { name }: Relation,
  session: SessionStore,
): void {
  const { messages, error } = session.getState()
  const answer = messages[messages.length - 1]
  if (error || answer?.role !== 'assistant') return
  const query = onlyCodeBlock(answer.text)
  if (query === null) return
  const source = sqlTabForTools()
  const tabs = useTabsStore.getState()
  const id = tabs.newTab(`${query}\n`, `${name}: starter query`)
  tabs.setConnection(id, source?.connectionId ?? null)
}

/** "Explain the table": the answer goes to the assistant panel. */
export async function explainTable(relation: Relation): Promise<void> {
  await runAiAction(explainTableRequest(relation))
}

/** "Write a starter query": the query opens in a new tab after the answer. */
export async function writeStarterQuery(relation: Relation): Promise<void> {
  const session = await runAiAction(starterQueryRequest(relation))
  if (session) openStarterQuery(relation, session)
}

/** The schema of a graph connector that has the relationship types. */
const CYPHER_RELATIONSHIPS = 'relationships'

/** An SQL identifier in double quotes. A quote in the name doubles. */
function quoteIdentifier(name: string): string {
  return `"${name.replace(/"/g, '""')}"`
}

/** The statement that reads the first 100 rows, in the language of the engine. */
export function firstRowsStatement(
  { schema, name }: Relation,
  language: QueryLanguage,
): string {
  if (language === 'mongodb-shell') {
    return `db.getSiblingDB(${JSON.stringify(schema)}).getCollection(${JSON.stringify(name)}).find().limit(100)`
  }
  if (language === 'cypher') {
    // A graph connector has the node labels in one schema and the relationship
    // types in a second one.
    const isRelationship = schema === CYPHER_RELATIONSHIPS
    // An old parser of Cypher reads a Unicode escape also in backticks. Thus a name
    // with a backslash goes into a string, where the escapes are known.
    if (name.includes('\\')) {
      const text = `'${name.replace(/\\/g, '\\\\').replace(/'/g, "\\'")}'`
      return isRelationship
        ? `MATCH (a)-[r]->(b) WHERE type(r) = ${text} RETURN a, r, b LIMIT 100;`
        : `MATCH (n) WHERE ${text} IN labels(n) RETURN n LIMIT 100;`
    }
    const quoted = `\`${name.replace(/`/g, '``')}\``
    return isRelationship
      ? `MATCH (a)-[r:${quoted}]->(b) RETURN a, r, b LIMIT 100;`
      : `MATCH (n:${quoted}) RETURN n LIMIT 100;`
  }
  if (language === 'sql-mysql') {
    const quote = (part: string) => `\`${part.replace(/`/g, '``')}\``
    return `select * from ${quote(schema)}.${quote(name)} limit 100;`
  }
  if (language === 'sql-tsql') {
    const quote = (part: string) => `[${part.replace(/]/g, ']]')}]`
    return `select top 100 * from ${quote(schema)}.${quote(name)};`
  }
  if (language === 'sql-oracle') {
    return `select * from ${quoteIdentifier(schema)}.${quoteIdentifier(name)} fetch first 100 rows only;`
  }
  return `select * from ${quoteIdentifier(schema)}.${quoteIdentifier(name)} limit 100;`
}

/**
 * Ctrl+Enter: opens a new tab with the statement that reads the first 100 rows,
 * and runs it. The run confirmation of the environment applies.
 */
export async function queryRows(relation: Relation): Promise<void> {
  const source = sqlTabForTools()
  const connectionId = source?.connectionId ?? null
  const text = firstRowsStatement(relation, connectionLanguage(connectionId))
  const tabs = useTabsStore.getState()
  const id = tabs.newTab(`${text}\n`, `${relation.name}: first 100 rows`)
  tabs.setConnection(id, connectionId)
  if (connectionId) await requestRun(`${text}\n`, { type: 'all' })
}

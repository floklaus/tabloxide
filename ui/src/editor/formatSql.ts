import { format } from 'sql-formatter'
import type { Engine } from '../bindings'

/**
 * The SQL dialect of the formatter for each database engine. InfluxDB 3 uses the SQL
 * of Apache DataFusion, which follows the syntax of PostgreSQL.
 */
const LANGUAGES: Record<
  string,
  'postgresql' | 'duckdb' | 'mysql' | 'transactsql' | 'plsql'
> = {
  postgres: 'postgresql',
  duckdb: 'duckdb',
  influxdb: 'postgresql',
  mysql: 'mysql',
  sqlserver: 'transactsql',
  oracle: 'plsql',
}

export type FormatResult =
  { ok: true; text: string } | { ok: false; message: string }

/**
 * Formats SQL text. The keywords keep the case that the user typed.
 * A statement that the formatter cannot read gives a message and no text.
 */
export function formatSql(
  text: string,
  engine: Engine,
  tabWidth: number,
): FormatResult {
  if (!(engine in LANGUAGES)) {
    return { ok: false, message: 'The formatter knows only SQL.' }
  }
  try {
    const formatted = format(text, {
      language: LANGUAGES[engine],
      tabWidth,
      keywordCase: 'preserve',
      linesBetweenQueries: 1,
    })
    // Keep one line feed at the end if the text had one.
    const end = /\n$/.test(text) && !formatted.endsWith('\n') ? '\n' : ''
    return { ok: true, text: formatted + end }
  } catch (error) {
    const reason = error instanceof Error ? error.message.split('\n')[0] : ''
    return {
      ok: false,
      message: `The formatter cannot read this SQL. ${reason}`.trim(),
    }
  }
}

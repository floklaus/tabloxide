import type {
  EditCheck,
  EditOutcome_Serialize,
  EditTarget,
  RowChange_Deserialize,
} from '../../src/bindings'
import { OPEN_ORDERS } from './results'

/** The changes of the grid. Only `SELECT … FROM orders` without a join can change. */

export function editCheck(statement: string, columns: string[]): EditCheck {
  if (
    !/^\s*select\b[^;]*\bfrom\s+orders\b/i.test(statement) ||
    /\bjoin\b/i.test(statement)
  ) {
    return {
      type: 'read-only',
      reason: 'The statement must read one table, without a join.',
    }
  }
  return {
    type: 'editable',
    target: {
      schema: 'public',
      table: 'orders',
      columns,
      key: [0],
      read_only: [],
      can_update: true,
      can_delete: true,
      can_insert: true,
      is_atomic: true,
      detail: '',
    },
  }
}

function quote(value: string | null | undefined): string {
  return value == null ? 'NULL' : `'${value.replaceAll("'", "''")}'`
}

export function editStatements(
  target: EditTarget,
  changes: RowChange_Deserialize[],
): string[] {
  const table = `"${target.schema}"."${target.table}"`
  const where = (key: string[]) => `"${target.columns[0]}" = ${quote(key[0])}`
  const name = (column: number) => `"${target.columns[column]}"`
  return changes.map((change) => {
    if (change.type === 'delete') {
      return `DELETE FROM ${table} WHERE ${where(change.key)}`
    }
    if (change.type === 'insert') {
      if (change.cells.length === 0) {
        return `INSERT INTO ${table} DEFAULT VALUES RETURNING *`
      }
      const names = change.cells.map((cell) => name(cell.column)).join(', ')
      const values = change.cells.map((cell) => quote(cell.value)).join(', ')
      return `INSERT INTO ${table} (${names}) VALUES (${values}) RETURNING *`
    }
    return `UPDATE ${table} SET ${change.cells
      .map((cell) => `${name(cell.column)} = ${quote(cell.value)}`)
      .join(', ')} WHERE ${where(change.key)} RETURNING *`
  })
}

export function editApply(
  changes: RowChange_Deserialize[],
): EditOutcome_Serialize {
  let nextId = 100600
  const rows = changes.map((change) => {
    if (change.type === 'delete') return null
    if (change.type === 'insert') {
      // The fake database gives a new key and the defaults of the other columns.
      const row: (string | null)[] = [
        String(nextId++),
        null,
        '2026-11-29 10:00:00+01',
        '0.00',
      ]
      for (const cell of change.cells) row[cell.column] = cell.value ?? null
      return row
    }
    const row = OPEN_ORDERS.find((item) => item[0] === change.key[0])
    if (!row) return null
    const next = [...row]
    for (const cell of change.cells) next[cell.column] = cell.value ?? null
    return next
  })
  return { type: 'committed', rows }
}

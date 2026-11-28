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
      dialect: 'postgres',
      schema: 'public',
      table: 'orders',
      columns,
      key: [0],
      read_only: [],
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
  return changes.map((change) =>
    change.type === 'delete'
      ? `DELETE FROM ${table} WHERE ${where(change.key)}`
      : `UPDATE ${table} SET ${change.cells
          .map(
            (cell) => `"${target.columns[cell.column]}" = ${quote(cell.value)}`,
          )
          .join(', ')} WHERE ${where(change.key)} RETURNING *`,
  )
}

export function editApply(
  changes: RowChange_Deserialize[],
): EditOutcome_Serialize {
  const rows = changes.map((change) => {
    if (change.type === 'delete') return null
    const row = OPEN_ORDERS.find((item) => item[0] === change.key[0])
    if (!row) return null
    const next = [...row]
    for (const cell of change.cells) next[cell.column] = cell.value ?? null
    return next
  })
  return { type: 'committed', rows }
}

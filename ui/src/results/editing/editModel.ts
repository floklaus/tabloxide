import type { EditTarget, RowChange_Deserialize } from '../../bindings'
import type { Row } from '../gridModel'

/**
 * The changes of a result that are not committed. `cells` has the new value of each
 * changed cell by row and by column. `deleted` has the rows to delete. A row number
 * is the position of the row in the result.
 */
export type PendingEdits = {
  cells: Readonly<Record<number, Readonly<Record<number, string | null>>>>
  deleted: readonly number[]
}

export const NO_EDITS: PendingEdits = { cells: {}, deleted: [] }

/** The value that the grid shows: the new value if the cell changed, else the value of the row. */
export function cellValue(
  edits: PendingEdits,
  row: number,
  column: number,
  original: string | null,
): string | null {
  const changed = edits.cells[row]
  return changed && column in changed ? changed[column] : original
}

export function isCellChanged(
  edits: PendingEdits,
  row: number,
  column: number,
): boolean {
  const changed = edits.cells[row]
  return changed !== undefined && column in changed
}

export function isRowDeleted(edits: PendingEdits, row: number): boolean {
  return edits.deleted.includes(row)
}

/** Removes the change of one cell. A row without changed cells leaves the list. */
export function undoCell(
  edits: PendingEdits,
  row: number,
  column: number,
): PendingEdits {
  const changed = edits.cells[row]
  if (!changed || !(column in changed)) return edits
  const { [column]: _removed, ...rest } = changed
  const { [row]: _row, ...otherRows } = edits.cells
  const cells =
    Object.keys(rest).length > 0 ? { ...otherRows, [row]: rest } : otherRows
  return { ...edits, cells }
}

/** Sets the new value of a cell. The value of the row removes the change. */
export function setCell(
  edits: PendingEdits,
  row: number,
  column: number,
  value: string | null,
  original: string | null,
): PendingEdits {
  if (value === original) return undoCell(edits, row, column)
  return {
    ...edits,
    cells: { ...edits.cells, [row]: { ...edits.cells[row], [column]: value } },
  }
}

/** Marks the rows for a delete, or removes the mark. */
export function setDeleted(
  edits: PendingEdits,
  rows: readonly number[],
  isDeleted: boolean,
): PendingEdits {
  const others = edits.deleted.filter((row) => !rows.includes(row))
  const deleted = isDeleted ? [...others, ...rows] : others
  return { ...edits, deleted: [...new Set(deleted)].sort((a, b) => a - b) }
}

export type EditCounts = { changedRows: number; deletedRows: number }

export function editCounts(edits: PendingEdits): EditCounts {
  const changedRows = Object.keys(edits.cells)
    .map(Number)
    .filter((row) => !edits.deleted.includes(row)).length
  return { changedRows, deletedRows: edits.deleted.length }
}

export function hasEdits(edits: PendingEdits): boolean {
  const { changedRows, deletedRows } = editCounts(edits)
  return changedRows + deletedRows > 0
}

/** The changes for the backend, and the row of each change. Updates come before deletes. */
export function toChanges(
  edits: PendingEdits,
  rows: readonly Row[],
  target: EditTarget,
): { changes: RowChange_Deserialize[]; rowOfChange: number[] } {
  const keyOf = (row: number) =>
    target.key.map((column) => {
      const value = rows[row]?.[column]
      // A key value of an other row could match the wrong row.
      if (value === undefined || value === null) {
        throw new Error(
          'A changed row is not in the result now. Run the statement again.',
        )
      }
      return value
    })
  const updated = Object.keys(edits.cells)
    .map(Number)
    .filter((row) => !edits.deleted.includes(row))
    .sort((a, b) => a - b)
  const changes: RowChange_Deserialize[] = [
    ...updated.map((row) => ({
      type: 'update' as const,
      key: keyOf(row),
      cells: Object.entries(edits.cells[row]).map(([column, value]) => ({
        column: Number(column),
        value,
      })),
    })),
    ...edits.deleted.map((row) => ({
      type: 'delete' as const,
      key: keyOf(row),
    })),
  ]
  return { changes, rowOfChange: [...updated, ...edits.deleted] }
}

/**
 * The rows after a commit. An updated row gets the row that the database returned,
 * and a deleted row leaves the result.
 */
export function committedRows(
  rows: readonly Row[],
  rowOfChange: readonly number[],
  returned: readonly (Row | null)[],
): Row[] {
  const replaced = new Map<number, Row | null>()
  rowOfChange.forEach((row, index) =>
    replaced.set(row, returned[index] ?? null),
  )
  return rows.flatMap((row, index) => {
    if (!replaced.has(index)) return [row]
    const next = replaced.get(index)
    return next ? [next] : []
  })
}

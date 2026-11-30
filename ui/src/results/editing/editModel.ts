import type { EditTarget, RowChange_Deserialize } from '../../bindings'
import type { Row } from '../gridModel'

/** The cells of one row by column. */
type RowCells = Readonly<Record<number, string | null>>

/**
 * The changes of a result that are not committed. `cells` has the new value of each
 * changed cell by row and by column. `deleted` has the rows to delete. A row number
 * is the position of the row in the result. `inserted` has the new rows, with the
 * cells that the user set. The grid shows them after the rows of the result.
 */
export type PendingEdits = {
  cells: Readonly<Record<number, RowCells>>
  deleted: readonly number[]
  inserted: readonly RowCells[]
}

export const NO_EDITS: PendingEdits = { cells: {}, deleted: [], inserted: [] }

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

/** Adds a new row without cells. Each column has its default value. */
export function addRow(edits: PendingEdits): PendingEdits {
  return { ...edits, inserted: [...edits.inserted, {}] }
}

/**
 * The value of a cell of the new row `index`: the value that the user set, or
 * `undefined` for the default value of the column.
 */
export function newCellValue(
  edits: PendingEdits,
  index: number,
  column: number,
): string | null | undefined {
  const cells = edits.inserted[index]
  return cells && column in cells ? cells[column] : undefined
}

export function setNewCell(
  edits: PendingEdits,
  index: number,
  column: number,
  value: string | null,
): PendingEdits {
  if (!edits.inserted[index]) return edits
  const inserted = edits.inserted.map((cells, i) =>
    i === index ? { ...cells, [column]: value } : cells,
  )
  return { ...edits, inserted }
}

/** Gives a cell of a new row the default value of its column again. */
export function undoNewCell(
  edits: PendingEdits,
  index: number,
  column: number,
): PendingEdits {
  const cells = edits.inserted[index]
  if (!cells || !(column in cells)) return edits
  const { [column]: _removed, ...rest } = cells
  const inserted = edits.inserted.map((item, i) => (i === index ? rest : item))
  return { ...edits, inserted }
}

/** Removes new rows. A new row has nothing to delete in the database. */
export function removeNewRows(
  edits: PendingEdits,
  indexes: readonly number[],
): PendingEdits {
  const inserted = edits.inserted.filter((_, i) => !indexes.includes(i))
  return { ...edits, inserted }
}

export type EditCounts = {
  changedRows: number
  deletedRows: number
  newRows: number
}

export function editCounts(edits: PendingEdits): EditCounts {
  const changedRows = Object.keys(edits.cells)
    .map(Number)
    .filter((row) => !edits.deleted.includes(row)).length
  return {
    changedRows,
    deletedRows: edits.deleted.length,
    newRows: edits.inserted.length,
  }
}

export function hasEdits(edits: PendingEdits): boolean {
  const { changedRows, deletedRows, newRows } = editCounts(edits)
  return changedRows + deletedRows + newRows > 0
}

function cellList(cells: RowCells) {
  return Object.entries(cells).map(([column, value]) => ({
    column: Number(column),
    value,
  }))
}

/**
 * The changes for the backend, and the row of each change. Updates come first,
 * then deletes, then new rows. A deleted row can thus give its key to a new row.
 * The row of a new row is its position after the rows of the result.
 */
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
      cells: cellList(edits.cells[row]),
    })),
    ...edits.deleted.map((row) => ({
      type: 'delete' as const,
      key: keyOf(row),
    })),
    ...edits.inserted.map((cells) => ({
      type: 'insert' as const,
      cells: cellList(cells),
    })),
  ]
  const newRows = edits.inserted.map((_, index) => rows.length + index)
  return { changes, rowOfChange: [...updated, ...edits.deleted, ...newRows] }
}

/**
 * The rows after a commit. An updated row gets the row that the database returned,
 * a deleted row leaves the result, and a new row comes at the end, as the database
 * stored it.
 */
export function committedRows(
  rows: readonly Row[],
  rowOfChange: readonly number[],
  returned: readonly (Row | null)[],
): Row[] {
  const replaced = new Map<number, Row | null>()
  const added: Row[] = []
  rowOfChange.forEach((row, index) => {
    const next = returned[index] ?? null
    if (row < rows.length) replaced.set(row, next)
    else if (next) added.push(next)
  })
  const kept = rows.flatMap((row, index) => {
    if (!replaced.has(index)) return [row]
    const next = replaced.get(index)
    return next ? [next] : []
  })
  return [...kept, ...added]
}

/**
 * The rows and the pending changes after a commit that stopped at a failure, in an
 * engine without a transaction. The first `returned.length` changes stay in the
 * database. The grid shows them as committed, and the other changes stay pending.
 * `rowAfter` gives the new row number of a row number of the changes.
 */
export function afterPartialCommit(
  edits: PendingEdits,
  rows: readonly Row[],
  rowOfChange: readonly number[],
  returned: readonly (Row | null)[],
): { rows: Row[]; edits: PendingEdits; rowAfter: (row: number) => number } {
  const done = rowOfChange.slice(0, returned.length)
  const nextRows = committedRows(rows, done, returned)
  const removed = done.filter(
    (row, index) => row < rows.length && returned[index] === null,
  )
  const doneNew = done
    .filter((row) => row >= rows.length)
    .map((row) => row - rows.length)
  const keptNew = edits.inserted
    .map((_, index) => index)
    .filter((index) => !doneNew.includes(index))
  const rowAfter = (row: number) => {
    if (row >= rows.length) {
      return nextRows.length + keptNew.indexOf(row - rows.length)
    }
    return row - removed.filter((gone) => gone < row).length
  }
  const cells = Object.fromEntries(
    Object.entries(edits.cells)
      .map(([row, values]) => [Number(row), values] as const)
      .filter(([row]) => !done.includes(row))
      .map(([row, values]) => [rowAfter(row), values]),
  )
  return {
    rows: nextRows,
    edits: {
      cells,
      deleted: edits.deleted.filter((row) => !done.includes(row)).map(rowAfter),
      inserted: keptNew.map((index) => edits.inserted[index]),
    },
    rowAfter,
  }
}

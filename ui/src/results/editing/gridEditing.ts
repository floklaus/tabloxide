import type { MenuItem } from '../../shell/menu/menuModel'
import {
  isCellChanged,
  isRowDeleted,
  newCellValue,
  type PendingEdits,
} from './editModel'

/**
 * What the grid needs to change cells, delete rows, and add rows. Row numbers are
 * positions in the result. A new row has a number after the rows of the result.
 */
export type GridEditing = {
  edits: PendingEdits
  /** The number of rows of the result. A larger row number is a new row. */
  resultRows: number
  /** The row of the change that failed in the last commit. */
  errorRow: number | null
  /** `null` before the check of the result, then `true` if the rows can change. */
  isEditable: boolean | null
  /** `true` for a column whose grid text does not give the same value back. */
  isColumnReadOnly: (column: number) => boolean
  /** Checks the result before the first change. Resolves `false` if the rows cannot change. */
  begin: () => Promise<boolean>
  setCell: (row: number, column: number, value: string | null) => void
  undoCell: (row: number, column: number) => void
  setDeleted: (rows: number[], isDeleted: boolean) => void
  /** Adds a new row. Resolves its row number, or `null` if the rows cannot change. */
  addRow: () => Promise<number | null>
}

export function isNewRow(editing: GridEditing, row: number): boolean {
  return row >= editing.resultRows
}

/** The label of the delete action for the rows. */
export function deleteLabel(editing: GridEditing, rows: number[]): string {
  const isRestore =
    rows.length > 0 && rows.every((row) => isRowDeleted(editing.edits, row))
  const noun = rows.length <= 1 ? 'row' : `${rows.length} rows`
  if (rows.length > 0 && rows.every((row) => isNewRow(editing, row))) {
    return `Remove the new ${noun}`
  }
  return isRestore ? `Restore the ${noun}` : `Delete the ${noun}`
}

/** Deletes the rows, or restores them if each of them is deleted. A new row leaves the grid. */
export async function toggleDeleted(editing: GridEditing, rows: number[]) {
  if (rows.length === 0 || !(await editing.begin())) return
  const isRestore = rows.every((row) => isRowDeleted(editing.edits, row))
  editing.setDeleted(rows, !isRestore)
}

/** `true` if the cell has a value that is not committed. */
export function isCellPending(
  editing: GridEditing,
  row: number,
  column: number,
): boolean {
  return isNewRow(editing, row)
    ? newCellValue(editing.edits, row - editing.resultRows, column) !==
        undefined
    : isCellChanged(editing.edits, row, column)
}

/** The edit actions of the context menu of a cell. */
export function cellMenuItems(
  editing: GridEditing,
  cell: { row: number; column: number },
  rows: number[],
  startEdit: () => void,
): MenuItem[] {
  const isLocked =
    isRowDeleted(editing.edits, cell.row) ||
    editing.isColumnReadOnly(cell.column)
  const setNull = async () => {
    if (await editing.begin()) editing.setCell(cell.row, cell.column, null)
  }
  const addRow = async () => {
    await editing.addRow()
  }
  return [
    {
      kind: 'action',
      label: 'Edit the cell',
      shortcut: 'F2',
      disabled: isLocked,
      run: startEdit,
    },
    {
      kind: 'action',
      label: 'Set to NULL',
      disabled: isLocked,
      run: () => void setNull(),
    },
    {
      kind: 'action',
      label: isNewRow(editing, cell.row)
        ? 'Use the default value'
        : 'Undo the change of the cell',
      disabled: !isCellPending(editing, cell.row, cell.column),
      run: () => editing.undoCell(cell.row, cell.column),
    },
    { kind: 'separator' },
    {
      kind: 'action',
      label: 'Add a row',
      shortcut: 'Insert',
      run: () => void addRow(),
    },
    {
      kind: 'action',
      label: deleteLabel(editing, rows),
      shortcut: 'Delete',
      run: () => void toggleDeleted(editing, rows),
    },
  ]
}

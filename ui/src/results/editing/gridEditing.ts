import type { MenuItem } from '../../shell/menu/menuModel'
import { isCellChanged, isRowDeleted, type PendingEdits } from './editModel'

/** What the grid needs to change cells and delete rows. Row numbers are positions in the result. */
export type GridEditing = {
  edits: PendingEdits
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
}

/** The label of the delete action for the rows. */
export function deleteLabel(editing: GridEditing, rows: number[]): string {
  const isRestore =
    rows.length > 0 && rows.every((row) => isRowDeleted(editing.edits, row))
  const noun = rows.length <= 1 ? 'row' : `${rows.length} rows`
  return isRestore ? `Restore the ${noun}` : `Delete the ${noun}`
}

/** Deletes the rows, or restores them if each of them is deleted. */
export async function toggleDeleted(editing: GridEditing, rows: number[]) {
  if (rows.length === 0 || !(await editing.begin())) return
  const isRestore = rows.every((row) => isRowDeleted(editing.edits, row))
  editing.setDeleted(rows, !isRestore)
}

/** The edit actions of the context menu of a cell. */
export function cellMenuItems(
  editing: GridEditing,
  cell: { row: number; column: number },
  rows: number[],
  startEdit: () => void,
): MenuItem[] {
  const isDeleted =
    isRowDeleted(editing.edits, cell.row) ||
    editing.isColumnReadOnly(cell.column)
  const setNull = async () => {
    if (await editing.begin()) editing.setCell(cell.row, cell.column, null)
  }
  return [
    {
      kind: 'action',
      label: 'Edit the cell',
      shortcut: 'F2',
      disabled: isDeleted,
      run: startEdit,
    },
    {
      kind: 'action',
      label: 'Set to NULL',
      disabled: isDeleted,
      run: () => void setNull(),
    },
    {
      kind: 'action',
      label: 'Undo the change of the cell',
      disabled: !isCellChanged(editing.edits, cell.row, cell.column),
      run: () => editing.undoCell(cell.row, cell.column),
    },
    { kind: 'separator' },
    {
      kind: 'action',
      label: deleteLabel(editing, rows),
      shortcut: 'Delete',
      run: () => void toggleDeleted(editing, rows),
    },
  ]
}

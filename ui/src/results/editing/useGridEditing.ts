import { useEffect, useMemo } from 'react'
import { useEngineStore } from '../../engines/engineStore'
import { canEditRows } from './canEditRows'
import { activeQueryStore, useQuery } from '../../query/queryStore'
import { useWorkspaceStore } from '../../workspace/workspaceStore'
import {
  addNewRow,
  beginEdit,
  checkEdit,
  editCell,
  editSessionOf,
  markDeleted,
  undoCellEdit,
} from './editActions'
import type { GridEditing } from './gridEditing'

/** `true` if the engine of the connection of the tab can change rows in the grid. */
function useCanEditRows(): boolean {
  const connectionId = useQuery((state) => state.session?.connectionId)
  const connections = useWorkspaceStore((state) => state.workspace?.connections)
  // The engine list changes when a connector starts.
  useEngineStore((state) => state.engines)
  return canEditRows(connections ?? [], connectionId)
}

/**
 * The edit functions of the grid for the result `index` of the active tab, or
 * `undefined` if the engine cannot change rows. A complete result gets its check
 * at once. An open result gets it before the first change.
 */
export function useGridEditing(index: number): GridEditing | undefined {
  const canEdit = useCanEditRows()
  const session = useQuery((state) => editSessionOf(state, index))
  const isOpen = useQuery((state) => state.open?.index === index)
  const resultRows = useQuery((state) => {
    const outcome = state.statements[index]?.outcome
    return outcome?.type === 'rows' ? outcome.rows.length : 0
  })
  const hasCheck = session.check !== null

  useEffect(() => {
    if (canEdit && !isOpen && !hasCheck)
      void checkEdit(activeQueryStore(), index)
  }, [canEdit, isOpen, hasCheck, index])

  return useMemo(() => {
    if (!canEdit) return undefined
    const store = activeQueryStore()
    const { check } = session
    const isEditable =
      check === null || check === 'checking' ? null : check.type === 'editable'
    const target =
      check !== null && check !== 'checking' && check.type === 'editable'
        ? check.target
        : null
    return {
      edits: session.pending,
      resultRows,
      errorRow: session.errorRow,
      isEditable,
      allows: {
        update: target?.can_update ?? true,
        delete: target?.can_delete ?? true,
        insert: target?.can_insert ?? true,
      },
      isColumnReadOnly: (column) =>
        check !== null &&
        check !== 'checking' &&
        check.type === 'editable' &&
        check.target.read_only.includes(column),
      begin: () => beginEdit(store, index),
      setCell: (row, column, value) =>
        editCell(store, index, row, column, value),
      undoCell: (row, column) => undoCellEdit(store, index, row, column),
      addRow: async () => {
        if (!(await beginEdit(store, index))) return null
        // The check is complete now. A result without inserts adds no row.
        const done = editSessionOf(store.getState(), index).check
        const canInsert =
          done !== null &&
          done !== 'checking' &&
          done.type === 'editable' &&
          done.target.can_insert
        return canInsert ? addNewRow(store, index) : null
      },
      setDeleted: (rows, isDeleted) =>
        markDeleted(store, index, rows, isDeleted),
    }
  }, [canEdit, session, index, resultRows])
}

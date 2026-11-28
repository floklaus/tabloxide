import { useEffect, useMemo } from 'react'
import { findEngine } from '../../engines/engineStore'
import { activeQueryStore, useQuery } from '../../query/queryStore'
import { useWorkspaceStore } from '../../workspace/workspaceStore'
import {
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
  const engine = useWorkspaceStore(
    (state) =>
      state.workspace?.connections.find((item) => item.id === connectionId)
        ?.engine,
  )
  return (
    engine !== undefined &&
    findEngine(engine)?.info.capabilities.rowEdit === true
  )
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
    return {
      edits: session.pending,
      errorRow: session.errorRow,
      isEditable,
      isColumnReadOnly: (column) =>
        check !== null &&
        check !== 'checking' &&
        check.type === 'editable' &&
        check.target.read_only.includes(column),
      begin: () => beginEdit(store, index),
      setCell: (row, column, value) =>
        editCell(store, index, row, column, value),
      undoCell: (row, column) => undoCellEdit(store, index, row, column),
      setDeleted: (rows, isDeleted) =>
        markDeleted(store, index, rows, isDeleted),
    }
  }, [canEdit, session, index])
}

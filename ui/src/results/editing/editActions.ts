import { commands, type EditCheck } from '../../bindings'
import { toMessage } from '../../lib/errors'
import type { QueryState, QueryStore } from '../../query/queryStore'
import {
  NO_EDITS,
  addRow,
  afterPartialCommit,
  committedRows,
  removeNewRows,
  setCell,
  setDeleted,
  setNewCell,
  toChanges,
  undoCell,
  undoNewCell,
  type PendingEdits,
} from './editModel'

/** The state of the changes of one result. */
export type EditSession = {
  /** `null` before the check, `'checking'` while the backend checks the result. */
  check: EditCheck | 'checking' | null
  pending: PendingEdits
  isCommitting: boolean
  /** The cause of the last failed commit. */
  error: string | null
  /** The row of the change that failed, if the failure belongs to one row. */
  errorRow: number | null
  /** The text after the last commit, for example "Committed 3 changes.". */
  done: string | null
  /** `true` after the user tried to change a result that cannot change. */
  isRefused: boolean
  /**
   * The number of changes that stay in the database after a failed commit without
   * a transaction. 0 after a failed commit in a transaction.
   */
  kept: number
}

export const NO_EDIT_SESSION: EditSession = {
  check: null,
  pending: NO_EDITS,
  isCommitting: false,
  error: null,
  errorRow: null,
  done: null,
  isRefused: false,
  kept: 0,
}

export function editSessionOf(state: QueryState, index: number): EditSession {
  return state.edits[index] ?? NO_EDIT_SESSION
}

function update(
  store: QueryStore,
  index: number,
  change: (session: EditSession) => Partial<EditSession>,
) {
  const state = store.getState()
  const session = editSessionOf(state, index)
  store.setState({
    edits: { ...state.edits, [index]: { ...session, ...change(session) } },
  })
}

function rowsResult(state: QueryState, index: number) {
  const statement = state.statements[index]
  if (statement?.outcome.type !== 'rows') return null
  return { statement, outcome: statement.outcome }
}

/**
 * Asks the backend if the grid can change the rows of the result `index`. The check
 * can close an open result. Without `mayStopFetch`, it waits until the result is complete.
 */
export async function checkEdit(
  store: QueryStore,
  index: number,
  mayStopFetch = false,
): Promise<EditCheck | null> {
  const state = store.getState()
  const current = editSessionOf(state, index).check
  if (current !== null && current !== 'checking') return current
  const result = rowsResult(state, index)
  if (!state.session || !result || current === 'checking') return null
  if (state.open?.index === index) {
    if (!mayStopFetch) return null
    await state.stopFetch('edit')
  }
  const { statement, outcome } = result
  const text = state.ranSql.slice(statement.range.from, statement.range.to)
  update(store, index, () => ({ check: 'checking' }))
  let check: EditCheck
  try {
    const answer = await commands.resultEditCheck(
      state.session.id,
      text,
      outcome.columns.map((column) => column.name),
    )
    check =
      answer.status === 'ok'
        ? answer.data
        : { type: 'read-only', reason: answer.error.message }
  } catch (error) {
    check = { type: 'read-only', reason: toMessage(error) }
  }
  // A new run replaces the results while the check is in progress.
  if (store.getState().statements[index] !== statement) return null
  update(store, index, () => ({ check }))
  return check
}

function changePending(
  store: QueryStore,
  index: number,
  change: (pending: PendingEdits) => PendingEdits,
) {
  // The commit sends the changes of this moment. A change during the commit would be lost.
  if (editSessionOf(store.getState(), index).isCommitting) return
  update(store, index, (session) => ({
    pending: change(session.pending),
    error: null,
    errorRow: null,
    done: null,
  }))
}

/**
 * Checks the result before the first change. Resolves `true` if the rows can
 * change. Else the edit bar shows the cause.
 */
export async function beginEdit(
  store: QueryStore,
  index: number,
): Promise<boolean> {
  if (editSessionOf(store.getState(), index).isCommitting) return false
  const check = await checkEdit(store, index, true)
  if (check?.type === 'editable') return true
  if (check) update(store, index, () => ({ isRefused: true }))
  return false
}

/** Sets the new value of a cell. `null` is NULL. */
/** The number of rows of the result. A larger row number is a new row. */
function resultRowCount(store: QueryStore, index: number): number {
  return rowsResult(store.getState(), index)?.outcome.rows.length ?? 0
}

export function editCell(
  store: QueryStore,
  index: number,
  row: number,
  column: number,
  value: string | null,
) {
  const result = rowsResult(store.getState(), index)
  if (!result) return
  const count = result.outcome.rows.length
  if (row >= count) {
    changePending(store, index, (pending) =>
      setNewCell(pending, row - count, column, value),
    )
    return
  }
  const original = result.outcome.rows[row]?.[column]
  if (original === undefined) return
  changePending(store, index, (pending) =>
    setCell(pending, row, column, value, original),
  )
}

/** Removes the change of a cell. A cell of a new row gets its default value again. */
export function undoCellEdit(
  store: QueryStore,
  index: number,
  row: number,
  column: number,
) {
  const count = resultRowCount(store, index)
  changePending(store, index, (pending) =>
    row >= count
      ? undoNewCell(pending, row - count, column)
      : undoCell(pending, row, column),
  )
}

/**
 * Marks rows for a delete, or removes the mark. A new row has nothing to delete
 * in the database, thus it leaves the grid.
 */
export function markDeleted(
  store: QueryStore,
  index: number,
  rows: readonly number[],
  isDeleted: boolean,
) {
  const count = resultRowCount(store, index)
  const resultRows = rows.filter((row) => row < count)
  const newRows = rows.filter((row) => row >= count).map((row) => row - count)
  changePending(store, index, (pending) => {
    const marked = setDeleted(pending, resultRows, isDeleted)
    return isDeleted ? removeNewRows(marked, newRows) : marked
  })
}

/** Adds a new row. Returns its row number in the grid, after the rows of the result. */
export function addNewRow(store: QueryStore, index: number): number | null {
  const state = store.getState()
  if (!rowsResult(state, index) || editSessionOf(state, index).isCommitting) {
    return null
  }
  changePending(store, index, addRow)
  return (
    resultRowCount(store, index) +
    editSessionOf(store.getState(), index).pending.inserted.length -
    1
  )
}

export function discardEdits(store: QueryStore, index: number) {
  changePending(store, index, () => NO_EDITS)
}

/** The pending changes for the backend, or `null` if the result is not editable. */
function pendingChanges(store: QueryStore, index: number) {
  const state = store.getState()
  const session = editSessionOf(state, index)
  const result = rowsResult(state, index)
  if (session.check === null || session.check === 'checking') return null
  if (session.check.type !== 'editable' || !result) return null
  const { target } = session.check
  return { target, ...toChanges(session.pending, result.outcome.rows, target) }
}

/** The statements that a commit runs, for the review before the commit. */
export async function editStatements(
  store: QueryStore,
  index: number,
): Promise<string[]> {
  const { session } = store.getState()
  const pending = pendingChanges(store, index)
  if (!session || !pending || pending.changes.length === 0) return []
  const result = await commands.resultEditStatements(
    session.id,
    pending.target,
    pending.changes,
  )
  if (result.status === 'error') throw new Error(result.error.message)
  return result.data
}

function commitText(count: number): string {
  return count === 1 ? 'Committed 1 change.' : `Committed ${count} changes.`
}

/** Commits the pending changes of the result `index` in one transaction. */
export async function commitEdits(store: QueryStore, index: number) {
  const state = store.getState()
  const statement = state.statements[index]
  let pending: ReturnType<typeof pendingChanges>
  try {
    pending = pendingChanges(store, index)
  } catch (error) {
    update(store, index, () => ({ error: toMessage(error) }))
    return
  }
  if (!state.session || !pending || pending.changes.length === 0) return
  if (editSessionOf(state, index).isCommitting) return
  /** A new run replaces the results while the commit is in progress. */
  const isCurrent = () => store.getState().statements[index] === statement
  // The commit uses the session. The backend closes the open result first.
  if (state.open) store.setState({ open: null, stopReason: 'edit' })
  update(store, index, () => ({
    isCommitting: true,
    error: null,
    errorRow: null,
  }))
  try {
    const answer = await commands.resultEditApply(
      state.session.id,
      pending.target,
      pending.changes,
    )
    // The answer belongs to a result that is not on the screen now.
    if (!isCurrent()) return
    if (answer.status === 'error') {
      update(store, index, () => ({ error: answer.error.message }))
      return
    }
    const outcome = answer.data
    if (outcome.type === 'failed') {
      const row =
        outcome.change == null ? null : pending.rowOfChange[outcome.change]
      if (outcome.committed.length === 0) {
        update(store, index, () => ({
          error: outcome.error.message,
          errorRow: row ?? null,
          kept: 0,
        }))
        return
      }
      // Without a transaction, the changes before the failure stay.
      const after = keepPartialCommit(
        store,
        index,
        pending.rowOfChange,
        outcome.committed,
      )
      update(store, index, () => ({
        error: outcome.error.message,
        errorRow:
          row === undefined || row === null || after === null
            ? null
            : after(row),
        kept: outcome.committed.length,
      }))
      return
    }
    replaceRows(store, index, pending.rowOfChange, outcome.rows)
    update(store, index, () => ({
      pending: NO_EDITS,
      done: commitText(pending.changes.length),
    }))
  } catch (error) {
    if (isCurrent()) update(store, index, () => ({ error: toMessage(error) }))
  } finally {
    // After a commit, the statement is the copy with the new rows.
    if (store.getState().edits[index]?.isCommitting) {
      update(store, index, () => ({ isCommitting: false }))
    }
  }
}

function replaceRows(
  store: QueryStore,
  index: number,
  rowOfChange: number[],
  returned: ((string | null)[] | null)[],
) {
  const statements = store.getState().statements.map((statement, i) => {
    if (i !== index || statement.outcome.type !== 'rows') return statement
    const rows = committedRows(statement.outcome.rows, rowOfChange, returned)
    // A positive number: rows that left. A negative number: new rows.
    const removed = statement.outcome.rows.length - rows.length
    const total = statement.outcome.total_rows
    return {
      ...statement,
      outcome: {
        ...statement.outcome,
        rows,
        total_rows: total === null ? null : total - removed,
      },
    }
  })
  store.setState({ statements })
}

/**
 * Shows the changes that a stopped commit kept, and keeps the others pending.
 * Returns the new row number of each row number of the changes.
 */
function keepPartialCommit(
  store: QueryStore,
  index: number,
  rowOfChange: number[],
  returned: ((string | null)[] | null)[],
): ((row: number) => number) | null {
  const state = store.getState()
  const session = editSessionOf(state, index)
  const statement = state.statements[index]
  if (statement?.outcome.type !== 'rows') return null
  const after = afterPartialCommit(
    session.pending,
    statement.outcome.rows,
    rowOfChange,
    returned,
  )
  const added = after.rows.length - statement.outcome.rows.length
  const total = statement.outcome.total_rows
  const statements = state.statements.map((item, i) =>
    i === index && item.outcome.type === 'rows'
      ? {
          ...item,
          outcome: {
            ...item.outcome,
            rows: after.rows,
            total_rows: total === null ? null : total + added,
          },
        }
      : item,
  )
  store.setState({ statements })
  update(store, index, () => ({ pending: after.edits }))
  return after.rowAfter
}

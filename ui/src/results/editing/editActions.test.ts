import { beforeEach, describe, expect, test, vi } from 'vitest'
import { commands, type EditTarget } from '../../bindings'
import { createQueryStore, type StatementReport } from '../../query/queryStore'
import {
  addNewRow,
  checkEdit,
  commitEdits,
  editCell,
  editSessionOf,
  markDeleted,
} from './editActions'

vi.mock('../../bindings', async () =>
  (await import('../../test/mockBindings')).createBindingsMock(),
)
vi.mock('@tauri-apps/plugin-dialog', () => ({ save: vi.fn() }))

const resultEditCheck = vi.mocked(commands.resultEditCheck)
const resultEditApply = vi.mocked(commands.resultEditApply)
const resultClose = vi.mocked(commands.resultClose)
const queryRun = vi.mocked(commands.queryRun)

const SQL = 'SELECT 1;\nSELECT * FROM users'
const TARGET: EditTarget = {
  schema: 'public',
  table: 'users',
  columns: ['id', 'name'],
  key: [0],
  read_only: [],
  can_update: true,
  can_delete: true,
  can_insert: true,
  is_atomic: true,
  detail: '',
}

function usersStatement(): StatementReport {
  return {
    range: { from: 10, to: SQL.length },
    elapsed_ms: 2,
    messages: [],
    outcome: {
      type: 'rows',
      columns: [
        { name: 'id', type_name: 'int4', kind: 'number' },
        { name: 'name', type_name: 'text', kind: 'text' },
      ],
      rows: [
        ['1', 'Ann'],
        ['2', 'Bob'],
        ['3', 'Cy'],
      ],
      is_complete: true,
      total_rows: 3,
    },
  }
}

let store = createQueryStore()

function rows() {
  const { outcome } = store.getState().statements[1]
  return outcome.type === 'rows' ? outcome.rows : []
}

beforeEach(() => {
  vi.clearAllMocks()
  store = createQueryStore()
  store.setState({
    session: { id: 4, connectionId: 'c', version: '17' },
    ranSql: SQL,
    statements: [usersStatement(), usersStatement()],
    selected: 1,
  })
  resultEditCheck.mockResolvedValue({
    status: 'ok',
    data: { type: 'editable', target: TARGET },
  })
})

describe('the changes of a result', () => {
  test('the check sends the statement of the result and its column names', async () => {
    const check = await checkEdit(store, 1)

    expect(resultEditCheck).toHaveBeenCalledWith(4, 'SELECT * FROM users', [
      'id',
      'name',
    ])
    expect(check).toEqual({ type: 'editable', target: TARGET })
    expect(editSessionOf(store.getState(), 1).check).toEqual(check)
  })

  test('the check waits for an open result, unless it may stop the fetch', async () => {
    store.setState({ open: { resultId: 9, index: 1 } })

    expect(await checkEdit(store, 1)).toBeNull()
    expect(resultEditCheck).not.toHaveBeenCalled()

    await checkEdit(store, 1, true)
    expect(resultClose).toHaveBeenCalledWith(4, 9)
    expect(store.getState().stopReason).toBe('edit')
    expect(resultEditCheck).toHaveBeenCalled()
  })

  test('a commit replaces the changed rows and removes the deleted rows', async () => {
    await checkEdit(store, 1)
    editCell(store, 1, 2, 1, 'Cyd')
    markDeleted(store, 1, [0], true)
    resultEditApply.mockResolvedValue({
      status: 'ok',
      data: { type: 'committed', rows: [['3', 'CYD'], null] },
    })

    await commitEdits(store, 1)

    expect(resultEditApply).toHaveBeenCalledWith(4, TARGET, [
      { type: 'update', key: ['3'], cells: [{ column: 1, value: 'Cyd' }] },
      { type: 'delete', key: ['1'] },
    ])
    expect(rows()).toEqual([
      ['2', 'Bob'],
      ['3', 'CYD'],
    ])
    const session = editSessionOf(store.getState(), 1)
    expect(session.pending.deleted).toEqual([])
    expect(session.done).toBe('Committed 2 changes.')
    const outcome = store.getState().statements[1].outcome
    expect(outcome.type === 'rows' && outcome.total_rows).toBe(2)
  })

  test('a failed commit keeps the rows and the changes, and names the row', async () => {
    await checkEdit(store, 1)
    editCell(store, 1, 1, 1, 'Bobby')
    resultEditApply.mockResolvedValue({
      status: 'ok',
      data: {
        type: 'failed',
        change: 0,
        error: {
          kind: 'other',
          message: 'The row is not in the table now.',
          detail: null,
          hint: null,
          code: null,
          position: null,
        },
        committed: [],
      },
    })

    await commitEdits(store, 1)

    const session = editSessionOf(store.getState(), 1)
    expect(session.error).toBe('The row is not in the table now.')
    expect(session.errorRow).toBe(1)
    expect(session.pending.cells).toEqual({ 1: { 1: 'Bobby' } })
    expect(rows()[1]).toEqual(['2', 'Bob'])
  })

  test('a new run removes the changes', async () => {
    await checkEdit(store, 1)
    editCell(store, 1, 0, 1, 'Anne')
    queryRun.mockResolvedValue({
      status: 'ok',
      data: { statements: [usersStatement()], open_result: null },
    })

    await store.getState().run('SELECT * FROM users', { type: 'all' })

    expect(store.getState().edits).toEqual({})
  })

  test('a commit answer for a result that a new run replaced changes nothing', async () => {
    await checkEdit(store, 1)
    editCell(store, 1, 0, 1, 'Anne')
    let answer: (
      value: Awaited<ReturnType<typeof commands.resultEditApply>>,
    ) => void = () => {}
    resultEditApply.mockReturnValue(
      new Promise((resolve) => {
        answer = resolve
      }),
    )
    const commit = commitEdits(store, 1)
    const replaced = [usersStatement(), usersStatement()]
    store.setState({ statements: replaced, edits: {} })

    answer({ status: 'ok', data: { type: 'committed', rows: [['1', 'X']] } })
    await commit

    expect(store.getState().statements).toBe(replaced)
    expect(store.getState().edits).toEqual({})
  })

  test('during a commit, edits and runs wait', async () => {
    await checkEdit(store, 1)
    editCell(store, 1, 0, 1, 'Anne')
    let answer: (
      value: Awaited<ReturnType<typeof commands.resultEditApply>>,
    ) => void = () => {}
    resultEditApply.mockReturnValue(
      new Promise((resolve) => {
        answer = resolve
      }),
    )
    const commit = commitEdits(store, 1)

    editCell(store, 1, 1, 1, 'Bobby')
    await store.getState().run('SELECT 2', { type: 'all' })

    expect(editSessionOf(store.getState(), 1).pending.cells).toEqual({
      0: { 1: 'Anne' },
    })
    expect(queryRun).not.toHaveBeenCalled()
    answer({ status: 'ok', data: { type: 'committed', rows: [['1', 'Anne']] } })
    await commit
    expect(editSessionOf(store.getState(), 1).isCommitting).toBe(false)
  })

  test('a commit sends a new row and adds the stored row at the end', async () => {
    await checkEdit(store, 1)
    const row = addNewRow(store, 1)
    expect(row).toBe(3)
    editCell(store, 1, 3, 1, 'Dee')
    resultEditApply.mockResolvedValue({
      status: 'ok',
      data: { type: 'committed', rows: [['4', 'Dee']] },
    })

    await commitEdits(store, 1)

    expect(resultEditApply).toHaveBeenCalledWith(4, TARGET, [
      { type: 'insert', cells: [{ column: 1, value: 'Dee' }] },
    ])
    expect(rows().at(-1)).toEqual(['4', 'Dee'])
    const outcome = store.getState().statements[1].outcome
    expect(outcome.type === 'rows' && outcome.total_rows).toBe(4)
    expect(editSessionOf(store.getState(), 1).pending.inserted).toEqual([])
  })

  test('a commit without a transaction that stops keeps its done changes', async () => {
    resultEditCheck.mockResolvedValue({
      status: 'ok',
      data: { type: 'editable', target: { ...TARGET, is_atomic: false } },
    })
    await checkEdit(store, 1)
    editCell(store, 1, 0, 1, 'Anne')
    editCell(store, 1, 2, 1, 'Cyd')
    resultEditApply.mockResolvedValue({
      status: 'ok',
      data: {
        type: 'failed',
        change: 1,
        error: {
          kind: 'database',
          message: 'refused',
          detail: null,
          hint: null,
          code: null,
          position: null,
        },
        committed: [['1', 'Anne']],
      },
    })

    await commitEdits(store, 1)

    expect(rows()[0]).toEqual(['1', 'Anne'])
    const session = editSessionOf(store.getState(), 1)
    expect(session.kept).toBe(1)
    expect(session.pending.cells).toEqual({ 2: { 1: 'Cyd' } })
    expect(session.errorRow).toBe(2)
  })
})

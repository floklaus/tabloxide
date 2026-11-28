import { describe, expect, test } from 'vitest'
import type { EditTarget } from '../../bindings'
import {
  NO_EDITS,
  cellValue,
  committedRows,
  editCounts,
  hasEdits,
  isCellChanged,
  setCell,
  setDeleted,
  toChanges,
  undoCell,
} from './editModel'

const TARGET: EditTarget = {
  schema: 'public',
  table: 'users',
  columns: ['id', 'name', 'note'],
  key: [0],
  dialect: 'postgres',
  read_only: [],
}

const ROWS = [
  ['1', 'Ann', null],
  ['2', 'Bob', 'x'],
  ['3', 'Cy', 'y'],
]

describe('the pending edits of a result', () => {
  test('a changed cell shows its new value, and NULL is a value', () => {
    const edits = setCell(NO_EDITS, 1, 2, null, 'x')

    expect(cellValue(edits, 1, 2, 'x')).toBeNull()
    expect(cellValue(edits, 1, 1, 'Bob')).toBe('Bob')
    expect(isCellChanged(edits, 1, 2)).toBe(true)
  })

  test('the value of the row removes the change', () => {
    const edits = setCell(
      setCell(NO_EDITS, 0, 1, 'Anne', 'Ann'),
      0,
      1,
      'Ann',
      'Ann',
    )

    expect(edits.cells).toEqual({})
    expect(hasEdits(edits)).toBe(false)
  })

  test('undo removes one cell and keeps the others of the row', () => {
    const edits = setCell(
      setCell(NO_EDITS, 0, 1, 'Anne', 'Ann'),
      0,
      2,
      'n',
      null,
    )

    const undone = undoCell(edits, 0, 1)

    expect(undone.cells).toEqual({ 0: { 2: 'n' } })
    expect(edits.cells).toEqual({ 0: { 1: 'Anne', 2: 'n' } })
  })

  test('a deleted row counts once, also if it has changed cells', () => {
    const edits = setDeleted(
      setCell(NO_EDITS, 0, 1, 'Anne', 'Ann'),
      [0, 2],
      true,
    )

    expect(editCounts(edits)).toEqual({ changedRows: 0, deletedRows: 2 })
    expect(setDeleted(edits, [0], false).deleted).toEqual([2])
  })

  test('the changes have the keys before the change, updates first', () => {
    let edits = setCell(NO_EDITS, 2, 1, 'Cyd', 'Cy')
    edits = setCell(edits, 0, 0, '10', '1')
    edits = setDeleted(edits, [1], true)

    const { changes, rowOfChange } = toChanges(edits, ROWS, TARGET)

    expect(changes).toEqual([
      { type: 'update', key: ['1'], cells: [{ column: 0, value: '10' }] },
      { type: 'update', key: ['3'], cells: [{ column: 1, value: 'Cyd' }] },
      { type: 'delete', key: ['2'] },
    ])
    expect(rowOfChange).toEqual([0, 2, 1])
  })

  test('after a commit, a row gets its new values and a deleted row leaves', () => {
    const rows = committedRows(ROWS, [2, 0], [['3', 'CYD', 'y'], null])

    expect(rows).toEqual([
      ['2', 'Bob', 'x'],
      ['3', 'CYD', 'y'],
    ])
  })

  test('a change of a row that is not in the result is an error', () => {
    const edits = setCell(NO_EDITS, 7, 1, 'x', null)

    expect(() => toChanges(edits, ROWS, TARGET)).toThrow(/not in the result/)
  })
})

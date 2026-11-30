import { describe, expect, test } from 'vitest'
import type { EditTarget } from '../../bindings'
import {
  NO_EDITS,
  addRow,
  afterPartialCommit,
  newCellValue,
  removeNewRows,
  setNewCell,
  undoNewCell,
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
  read_only: [],
  can_update: true,
  can_delete: true,
  can_insert: true,
  is_atomic: true,
  detail: '',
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

    expect(editCounts(edits)).toEqual({
      changedRows: 0,
      deletedRows: 2,
      newRows: 0,
    })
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

  test('a new row has only the cells that the user set, after the deletes', () => {
    let edits = addRow(addRow(NO_EDITS))
    edits = setNewCell(edits, 0, 1, 'Dee')
    edits = setNewCell(edits, 0, 2, null)
    edits = setDeleted(edits, [1], true)

    const { changes, rowOfChange } = toChanges(edits, ROWS, TARGET)

    expect(changes).toEqual([
      { type: 'delete', key: ['2'] },
      {
        type: 'insert',
        cells: [
          { column: 1, value: 'Dee' },
          { column: 2, value: null },
        ],
      },
      { type: 'insert', cells: [] },
    ])
    expect(rowOfChange).toEqual([1, 3, 4])
    expect(editCounts(edits)).toEqual({
      changedRows: 0,
      deletedRows: 1,
      newRows: 2,
    })
  })

  test('a cell of a new row has the default until the user sets it', () => {
    let edits = setNewCell(addRow(NO_EDITS), 0, 1, 'Dee')

    expect(newCellValue(edits, 0, 1)).toBe('Dee')
    expect(newCellValue(edits, 0, 2)).toBeUndefined()
    edits = undoNewCell(edits, 0, 1)
    expect(newCellValue(edits, 0, 1)).toBeUndefined()
    expect(hasEdits(edits)).toBe(true)
    expect(hasEdits(removeNewRows(edits, [0]))).toBe(false)
  })

  test('after a commit, new rows come at the end as the database stored them', () => {
    const rows = committedRows(ROWS, [1, 3], [null, ['4', 'Dee', null]])

    expect(rows).toEqual([
      ['1', 'Ann', null],
      ['3', 'Cy', 'y'],
      ['4', 'Dee', null],
    ])
  })

  test('a commit that stopped keeps its done changes and moves the rest', () => {
    // Changes: update row 2, delete row 0, insert new row 0, insert new row 1.
    let edits = setCell(NO_EDITS, 2, 1, 'Cyd', 'Cy')
    edits = setDeleted(edits, [0], true)
    edits = setNewCell(addRow(addRow(edits)), 1, 1, 'Eve')
    const { rowOfChange } = toChanges(edits, ROWS, TARGET)
    expect(rowOfChange).toEqual([2, 0, 3, 4])

    // The update and the delete stay. The first insert failed.
    const after = afterPartialCommit(edits, ROWS, rowOfChange, [
      ['3', 'Cyd', 'y'],
      null,
    ])

    expect(after.rows).toEqual([
      ['2', 'Bob', 'x'],
      ['3', 'Cyd', 'y'],
    ])
    expect(after.edits.cells).toEqual({})
    expect(after.edits.deleted).toEqual([])
    expect(after.edits.inserted).toEqual([{}, { 1: 'Eve' }])
    expect(after.rowAfter(3)).toBe(2)
    expect(after.rowAfter(4)).toBe(3)
  })
})

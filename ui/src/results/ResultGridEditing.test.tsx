import { render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { useState } from 'react'
import { afterAll, beforeAll, describe, expect, test, vi } from 'vitest'
import {
  NO_EDITS,
  addRow,
  removeNewRows,
  setCell,
  setDeleted,
  setNewCell,
  undoCell,
  undoNewCell,
} from './editing/editModel'
import type { GridEditing } from './editing/gridEditing'
import type { Column, Row } from './gridModel'
import { ResultGrid } from './ResultGrid'

const columns: Column[] = [
  { name: 'id', type_name: 'int4', kind: 'number' },
  { name: 'name', type_name: 'text', kind: 'text' },
]
const rows: Row[] = [
  ['1', 'Ann'],
  ['2', null],
  ['3', 'Cy'],
]

const sizes = { clientHeight: 400, clientWidth: 800 }
const original = Object.getOwnPropertyDescriptors(Element.prototype)

beforeAll(() => {
  for (const [name, value] of Object.entries(sizes)) {
    Object.defineProperty(Element.prototype, name, {
      configurable: true,
      get: () => value,
    })
  }
})

afterAll(() => {
  Object.defineProperty(
    Element.prototype,
    'clientHeight',
    original.clientHeight,
  )
  Object.defineProperty(Element.prototype, 'clientWidth', original.clientWidth)
})

/** A grid with the edit model of the application, and spies on each change. */
function EditableGrid(props: {
  canEdit: boolean
  spy: Partial<GridEditing>
  readOnly?: number[]
  allows?: GridEditing['allows']
}) {
  const [edits, setEdits] = useState(NO_EDITS)
  const count = rows.length
  const editing: GridEditing = {
    edits,
    resultRows: count,
    errorRow: null,
    isEditable: props.canEdit,
    allows: props.allows ?? { update: true, delete: true, insert: true },
    isColumnReadOnly: (column) => props.readOnly?.includes(column) ?? false,
    begin: async () => props.canEdit,
    setCell: (row, column, value) => {
      props.spy.setCell?.(row, column, value)
      setEdits((current) =>
        row >= count
          ? setNewCell(current, row - count, column, value)
          : setCell(current, row, column, value, rows[row][column]),
      )
    },
    undoCell: (row, column) =>
      setEdits((current) =>
        row >= count
          ? undoNewCell(current, row - count, column)
          : undoCell(current, row, column),
      ),
    setDeleted: (list, isDeleted) => {
      props.spy.setDeleted?.(list, isDeleted)
      setEdits((current) =>
        removeNewRows(
          setDeleted(
            current,
            list.filter((row) => row < count),
            isDeleted,
          ),
          list.filter((row) => row >= count).map((row) => row - count),
        ),
      )
    },
    addRow: async () => {
      if (!props.canEdit) return null
      setEdits((current) => addRow(current))
      return count + edits.inserted.length
    },
  }
  return (
    <ResultGrid
      columns={columns}
      rows={rows}
      hasMore={false}
      onNeedMore={vi.fn()}
      editing={editing}
    />
  )
}

function renderGrid(
  canEdit = true,
  readOnly: number[] = [],
  allows?: GridEditing['allows'],
) {
  const spy = { setCell: vi.fn(), setDeleted: vi.fn() }
  render(
    <EditableGrid
      canEdit={canEdit}
      spy={spy}
      readOnly={readOnly}
      allows={allows}
    />,
  )
  return { user: userEvent.setup(), spy }
}

function cell(row: number, column: number): HTMLElement {
  const bodyRows = screen.getAllByRole('row').slice(1)
  return within(bodyRows[row]).getAllByRole('gridcell')[column]
}

describe('the changes in the grid', () => {
  test('a double click opens the editor, and Enter keeps the new value', async () => {
    const { user, spy } = renderGrid()

    await user.dblClick(cell(0, 1))
    const editor = await screen.findByRole('textbox', {
      name: 'New value of name',
    })
    await user.clear(editor)
    await user.type(editor, 'Anne{Enter}')

    expect(spy.setCell).toHaveBeenCalledWith(0, 1, 'Anne')
    expect(cell(0, 1)).toHaveTextContent('Anne')
    expect(cell(0, 1)).toHaveClass('grid__cell--changed')
  })

  test('Esc closes the editor without a change', async () => {
    const { user, spy } = renderGrid()

    await user.click(cell(2, 1))
    await user.keyboard('{F2}')
    const editor = await screen.findByRole('textbox', {
      name: 'New value of name',
    })
    await user.type(editor, 'x{Escape}')

    expect(spy.setCell).not.toHaveBeenCalled()
    expect(screen.queryByRole('textbox')).toBeNull()
    expect(cell(2, 1)).toHaveTextContent('Cy')
  })

  test('a result that cannot change opens no editor', async () => {
    const { user } = renderGrid(false)

    await user.dblClick(cell(0, 1))

    await waitFor(() => expect(screen.queryByRole('textbox')).toBeNull())
    expect(screen.queryByRole('button', { name: /Delete the row/ })).toBeNull()
  })

  test('Delete marks the row of the selected cell, and a second Delete restores it', async () => {
    const { user, spy } = renderGrid()

    await user.click(cell(1, 0))
    await user.keyboard('{Delete}')

    expect(spy.setDeleted).toHaveBeenLastCalledWith([1], true)
    expect(screen.getAllByRole('row')[2]).toHaveClass('grid__row--deleted')
    expect(
      screen.getByRole('button', { name: 'Restore the row' }),
    ).toBeInTheDocument()

    await user.keyboard('{Delete}')
    expect(spy.setDeleted).toHaveBeenLastCalledWith([1], false)
  })

  test('the row numbers select rows for a delete', async () => {
    const { user, spy } = renderGrid()
    const numbers = screen.getAllByRole('rowheader')

    await user.click(numbers[0])
    await user.keyboard('{Shift>}')
    await user.click(numbers[2])
    await user.keyboard('{/Shift}')
    await user.click(screen.getByRole('button', { name: 'Delete the 3 rows' }))

    expect(spy.setDeleted).toHaveBeenCalledWith([0, 1, 2], true)
  })

  test('the menu of a cell sets the value to NULL and undoes the change', async () => {
    const { user, spy } = renderGrid()

    await user.pointer({ keys: '[MouseRight]', target: cell(0, 1) })
    await user.click(
      await screen.findByRole('menuitem', { name: 'Set to NULL' }),
    )
    await waitFor(() => expect(spy.setCell).toHaveBeenCalledWith(0, 1, null))
    expect(cell(0, 1)).toHaveTextContent('NULL')

    await user.pointer({ keys: '[MouseRight]', target: cell(0, 1) })
    await user.click(
      screen.getByRole('menuitem', { name: 'Undo the change of the cell' }),
    )
    expect(cell(0, 1)).toHaveTextContent('Ann')
  })
})

describe('cells that must not change', () => {
  test('an editor that closes without a change leaves a NULL cell NULL', async () => {
    const { user, spy } = renderGrid()

    await user.dblClick(cell(1, 1))
    await screen.findByRole('textbox', { name: 'New value of name' })
    await user.keyboard('{Enter}')

    expect(spy.setCell).not.toHaveBeenCalled()
    expect(cell(1, 1)).toHaveTextContent('NULL')
  })

  test('a read-only column opens no editor', async () => {
    const { user } = renderGrid(true, [1])

    await user.dblClick(cell(0, 1))

    await waitFor(() => expect(screen.queryByRole('textbox')).toBeNull())
  })
})

describe('new rows', () => {
  test('Add a row adds a new row at the end with the default in each cell', async () => {
    const { user } = renderGrid()

    await user.click(screen.getByRole('button', { name: 'Add a row' }))

    const last = screen.getAllByRole('row').at(-1)!
    expect(within(last).getByRole('rowheader')).toHaveTextContent('New')
    expect(last).toHaveClass('grid__row--new')
    expect(within(last).getAllByRole('gridcell')[1]).toHaveTextContent(
      'DEFAULT',
    )
  })

  test('the cells of a new row take values, and Delete removes the row', async () => {
    const { user, spy } = renderGrid()
    await user.click(cell(0, 0))
    await user.keyboard('{Insert}')

    await user.dblClick(cell(3, 1))
    await user.type(await screen.findByRole('textbox'), 'Dee{Enter}')
    expect(spy.setCell).toHaveBeenCalledWith(3, 1, 'Dee')
    expect(cell(3, 1)).toHaveTextContent('Dee')
    expect(cell(3, 0)).toHaveTextContent('DEFAULT')

    await user.click(cell(3, 0))
    expect(
      screen.getByRole('button', { name: 'Remove the new row' }),
    ).toBeInTheDocument()
    await user.keyboard('{Delete}')
    expect(spy.setDeleted).toHaveBeenLastCalledWith([3], true)
    expect(screen.getAllByRole('row')).toHaveLength(4)
  })
})

describe('a result that allows only new rows', () => {
  test('its cells do not change and its rows do not leave, but new rows come', async () => {
    const { user, spy } = renderGrid(true, [], {
      update: false,
      delete: false,
      insert: true,
    })

    await user.dblClick(cell(0, 1))
    await user.keyboard('{Delete}')
    expect(screen.queryByRole('textbox')).toBeNull()
    expect(spy.setDeleted).not.toHaveBeenCalled()

    await user.click(screen.getByRole('button', { name: 'Add a row' }))
    await user.dblClick(cell(3, 1))
    expect(await screen.findByRole('textbox')).toBeInTheDocument()
  })
})

describe('the selection after a commit', () => {
  test('new rows clear the row selection, and more rows keep it', async () => {
    const user = userEvent.setup()
    const props = { columns, hasMore: false, onNeedMore: vi.fn() }
    const { rerender } = render(<ResultGrid {...props} rows={rows} />)
    await user.click(screen.getAllByRole('rowheader')[1])
    expect(
      screen.getByRole('button', { name: 'Clear the row selection' }),
    ).toBeInTheDocument()

    rerender(<ResultGrid {...props} rows={[...rows, ['4', 'Dee']]} />)
    expect(
      screen.getByRole('button', { name: 'Clear the row selection' }),
    ).toBeInTheDocument()

    rerender(<ResultGrid {...props} rows={[rows[0], ['3', 'Cy']]} />)
    expect(
      screen.queryByRole('button', { name: 'Clear the row selection' }),
    ).toBeNull()
  })
})

import { render, screen, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { describe, expect, test, vi } from 'vitest'
import type { Column, Row } from '../../results/gridModel'
import type { ViewProps } from '../viewTypes'
import { GraphView } from './GraphView'
import { MAX_NODES } from './graphModel'

vi.mock('./GraphCanvas', () => import('./FakeGraphCanvas'))

const ann = {
  id: 'a',
  labels: ['Person'],
  properties: { name: 'Ann', born: 1964 },
}
const bob = { id: 'b', labels: ['Person'], properties: { name: 'Bob' } }
const matrix = {
  id: 'm',
  labels: ['Movie'],
  properties: { title: 'The Matrix' },
}
const acted = (id: string, start: string) => ({
  id,
  type: 'ACTED_IN',
  start,
  end: 'm',
  properties: { roles: ['Neo'] },
})

const columns: Column[] = [
  { name: 'p', type_name: 'NODE', kind: 'json' },
  { name: 'r', type_name: 'RELATIONSHIP', kind: 'json' },
  { name: 'm', type_name: 'NODE', kind: 'json' },
]
const cell = (value: unknown) => JSON.stringify(value)
const ROWS: Row[] = [
  [cell(ann), cell(acted('r1', 'a')), cell(matrix)],
  [cell(bob), cell(acted('r2', 'b')), cell(matrix)],
]

function renderView(props: Partial<ViewProps> = {}) {
  const onSettings = vi.fn()
  render(
    <GraphView
      columns={columns}
      rows={ROWS}
      hasMore={false}
      onNeedMore={vi.fn()}
      isComplete
      totalRows={2}
      settings={undefined}
      onSettings={onSettings}
      {...props}
    />,
  )
  return { user: userEvent.setup(), onSettings }
}

describe('GraphView', () => {
  test('says what the graph has, for each label and each type', () => {
    renderView()

    expect(screen.getByText('3 nodes and 2 relationships.')).toBeInTheDocument()
    const legend = screen.getByRole('list', {
      name: 'Labels and relationship types',
    })
    expect(
      within(legend)
        .getAllByRole('listitem')
        .map((item) => item.textContent),
    ).toEqual(['Person · 2', 'Movie · 1', 'ACTED_IN · 2'])
    const chart = screen.getByRole('img', {
      name: /3 nodes and 2 relationships/,
    })
    expect(chart).toHaveAccessibleName(/The Grid view has the same data/)
    expect(chart).toHaveAttribute('data-layout', 'force')
  })

  test('the layout buttons change the settings of the view', async () => {
    const { user, onSettings } = renderView({
      settings: { layout: 'circular' },
    })

    expect(screen.getByRole('button', { name: 'Circle' })).toHaveAttribute(
      'aria-pressed',
      'true',
    )
    await user.click(screen.getByRole('button', { name: 'Force' }))

    expect(onSettings).toHaveBeenCalledWith({ layout: 'force' })
  })

  test('the list of nodes selects a node and shows its properties', async () => {
    const { user } = renderView()

    await user.selectOptions(
      screen.getByRole('listbox', { name: 'Nodes' }),
      'a',
    )

    const details = screen.getByRole('region', { name: 'Details' })
    expect(within(details).getByText(':Person')).toBeInTheDocument()
    expect(within(details).getByText('born')).toBeInTheDocument()
    expect(within(details).getByText('1964')).toBeInTheDocument()
    expect(within(details).getByText('1 relationship')).toBeInTheDocument()
    expect(screen.getByRole('img', { name: /nodes/ })).toHaveAttribute(
      'data-selected',
      'a',
    )
  })

  test('a click on a relationship in the chart shows its type and its ends', async () => {
    const { user } = renderView()

    await user.click(
      screen.getByRole('button', { name: 'Chart relationship ACTED_IN r1' }),
    )

    const details = screen.getByRole('region', { name: 'Details' })
    expect(within(details).getByText(':ACTED_IN')).toBeInTheDocument()
    expect(
      within(details).getByText('From Ann to The Matrix'),
    ).toBeInTheDocument()
    expect(within(details).getByText('["Neo"]')).toBeInTheDocument()
  })

  test('without a selection the panel tells how to select', () => {
    renderView()

    expect(
      screen.getByText('Select a node in the graph or in the list.'),
    ).toBeInTheDocument()
  })

  test('a result with more rows says that the graph is a part', () => {
    renderView({ hasMore: true, isComplete: false, totalRows: null })

    expect(
      screen.getByText(
        /Graph of the first 2 rows\. The result has more rows\./,
      ),
    ).toBeInTheDocument()
  })

  test('a graph with too many nodes says how many it shows', () => {
    const rows: Row[] = Array.from({ length: MAX_NODES + 1 }, (_, index) => [
      cell({ id: `n${index}`, labels: ['Item'], properties: {} }),
      null,
      null,
    ])

    renderView({ rows, totalRows: rows.length })

    expect(
      screen.getByText(
        `The graph shows the first ${MAX_NODES} of ${MAX_NODES + 1} nodes.`,
        {
          exact: false,
        },
      ),
    ).toBeInTheDocument()
  })

  test('rows without graph values show a sentence and no chart', () => {
    renderView({ rows: [[null, null, null]] })

    expect(
      screen.getByText('The rows have no nodes and no relationships.'),
    ).toBeInTheDocument()
    expect(screen.queryByRole('img')).toBeNull()
  })
})

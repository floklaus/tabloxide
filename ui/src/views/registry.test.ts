import { expect, test } from 'vitest'
import { defaultViewFor, viewsFor } from './registry'

test('the grid is the first view of each result', () => {
  const views = viewsFor([{ name: 'n', type_name: null, kind: 'number' }])

  expect(views.map((view) => view.id)).toEqual(['grid', 'chart', 'profile'])
})

test('a view with the score 0 is not available', () => {
  expect(viewsFor([]).map((view) => view.id)).toEqual(['grid'])
})

test('the chart is before the profile, also for a result without a proposed chart', () => {
  const views = viewsFor([{ name: 'document', type_name: null, kind: 'json' }])

  expect(views.map((view) => view.id)).toEqual(['grid', 'chart', 'profile'])
})

test('a result with graph values has the graph view after the grid, and starts in it', () => {
  const columns = [
    { name: 'n', type_name: 'NODE', kind: 'json' as const },
    { name: 'name', type_name: 'STRING', kind: 'text' as const },
  ]

  const views = viewsFor(columns)

  expect(views.map((view) => view.id).slice(0, 2)).toEqual(['grid', 'graph'])
  expect(defaultViewFor(views, columns).id).toBe('graph')
})

test('a result without graph values starts in the grid', () => {
  const columns = [{ name: 'n', type_name: null, kind: 'number' as const }]

  expect(defaultViewFor(viewsFor(columns), columns).id).toBe('grid')
})

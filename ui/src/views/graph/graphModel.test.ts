import { describe, expect, test } from 'vitest'
import type { Column, Row } from '../../results/gridModel'
import {
  caption,
  graphCellText,
  graphScore,
  isGraphResult,
  MAX_NODES,
  MAX_RELATIONSHIPS,
  readGraph,
} from './graphModel'

const ann = {
  id: '4:db:0',
  labels: ['Person'],
  properties: { name: 'Ann', born: 1964 },
}
const bob = { id: '4:db:2', labels: ['Person'], properties: { name: 'Bob' } }
const matrix = {
  id: '4:db:1',
  labels: ['Movie'],
  properties: { title: 'The Matrix', released: 1999 },
}
const actedIn = {
  id: '5:db:0',
  type: 'ACTED_IN',
  start: '4:db:0',
  end: '4:db:1',
  properties: { roles: ['Neo'] },
}

const column = (name: string, type: string): Column => ({
  name,
  type_name: type,
  kind: type === 'STRING' ? 'text' : 'json',
})

const cell = (value: unknown) => JSON.stringify(value)

describe('the graph view of a result', () => {
  test('fits a result with nodes, relationships, or paths', () => {
    expect(graphScore([column('n', 'NODE')])).toBe(1)
    expect(graphScore([column('r', 'RELATIONSHIP')])).toBe(1)
    expect(graphScore([column('p', 'PATH')])).toBe(1)
    expect(graphScore([column('name', 'STRING')])).toBe(0)
    expect(graphScore([{ name: 'n', type_name: null, kind: 'json' }])).toBe(0)
    expect(isGraphResult([column('n', 'NODE')])).toBe(true)
    expect(isGraphResult([column('name', 'STRING')])).toBe(false)
  })

  test('reads each node and relationship one time', () => {
    const columns = [
      column('a', 'NODE'),
      column('r', 'RELATIONSHIP'),
      column('m', 'NODE'),
      column('name', 'STRING'),
    ]
    const rows: Row[] = [
      [cell(ann), cell(actedIn), cell(matrix), 'Ann'],
      [cell(ann), cell(actedIn), cell(matrix), 'Ann'],
      [cell(bob), null, cell(matrix), 'Bob'],
    ]

    const graph = readGraph(columns, rows)

    expect(graph.nodes.map((node) => node.id)).toEqual([
      '4:db:0',
      '4:db:1',
      '4:db:2',
    ])
    expect(graph.relationships).toHaveLength(1)
    expect(graph.relationships[0]).toMatchObject({
      type: 'ACTED_IN',
      start: '4:db:0',
      end: '4:db:1',
    })
    expect(graph.isTruncated).toBe(false)
  })

  test('reads the nodes and the relationships of a path and of a list', () => {
    const columns = [column('p', 'PATH'), column('people', 'LIST')]
    const path = { nodes: [ann, matrix], relationships: [actedIn] }
    const rows: Row[] = [[cell(path), cell([bob, 'not a node', 3])]]

    const graph = readGraph(columns, rows)

    expect(graph.nodes.map((node) => node.id).sort()).toEqual([
      '4:db:0',
      '4:db:1',
      '4:db:2',
    ])
    expect(graph.relationships).toHaveLength(1)
  })

  test('a relationship without its nodes gets nodes without labels at its ends', () => {
    const graph = readGraph([column('r', 'RELATIONSHIP')], [[cell(actedIn)]])

    expect(graph.nodes).toEqual([
      { id: '4:db:0', labels: [], properties: {}, isEnd: true },
      { id: '4:db:1', labels: [], properties: {}, isEnd: true },
    ])
    expect(graph.relationships).toHaveLength(1)
  })

  test('a cell that is not a graph value is not a node', () => {
    const columns = [column('n', 'NODE')]
    const rows: Row[] = [
      ['not json'],
      [cell({ id: 1, labels: 'x', properties: {} })],
      [cell({ id: 'a', labels: [], properties: {}, extra: 1 })],
      [null],
    ]

    expect(readGraph(columns, rows).nodes).toEqual([])
  })

  test('a large graph keeps its first nodes and says so', () => {
    const nodes = Array.from({ length: MAX_NODES + 5 }, (_, index) => ({
      id: `n${index}`,
      labels: ['Item'],
      properties: {},
    }))
    const last = {
      id: 'r',
      type: 'NEXT',
      start: 'n0',
      end: `n${MAX_NODES + 4}`,
      properties: {},
    }
    const rows: Row[] = nodes.map((node) => [cell(node), null])
    rows.push([null, cell(last)])

    const graph = readGraph(
      [column('n', 'NODE'), column('r', 'RELATIONSHIP')],
      rows,
    )

    expect(graph.nodes).toHaveLength(MAX_NODES)
    expect(graph.totalNodes).toBe(MAX_NODES + 5)
    expect(graph.isTruncated).toBe(true)
    expect(graph.relationships).toEqual([])
  })

  test('a graph with too many relationships keeps the first ones', () => {
    const nodes = [
      { id: 'a', labels: [], properties: {} },
      { id: 'b', labels: [], properties: {} },
    ]
    const rows: Row[] = Array.from(
      { length: MAX_RELATIONSHIPS + 3 },
      (_, index) => [
        cell(nodes[index % 2]),
        cell({
          id: `r${index}`,
          type: 'R',
          start: 'a',
          end: 'b',
          properties: {},
        }),
      ],
    )

    const graph = readGraph(
      [column('n', 'NODE'), column('r', 'RELATIONSHIP')],
      rows,
    )

    expect(graph.relationships).toHaveLength(MAX_RELATIONSHIPS)
    expect(graph.totalRelationships).toBe(MAX_RELATIONSHIPS + 3)
    expect(graph.isTruncated).toBe(true)
  })

  test('the caption of a node is its name, its title, or its first label', () => {
    expect(caption(ann)).toBe('Ann')
    expect(caption(matrix)).toBe('The Matrix')
    expect(
      caption({ id: 'x', labels: ['Tag'], properties: { weight: 2 } }),
    ).toBe('Tag')
    expect(caption({ id: 'x', labels: [], properties: {} })).toBe('x')
    expect(
      caption({ id: 'x', labels: [], properties: { name: 'a'.repeat(60) } }),
    ).toHaveLength(30)
  })
})

describe('the text of a graph value in the grid', () => {
  test('a node shows its labels and its properties as in Cypher', () => {
    expect(graphCellText('NODE', cell(ann))).toBe(
      '(:Person {name: "Ann", born: 1964})',
    )
  })

  test('a relationship shows its type and a path shows its steps', () => {
    expect(graphCellText('RELATIONSHIP', cell(actedIn))).toBe(
      '[:ACTED_IN {roles: ["Neo"]}]',
    )
    const path = { nodes: [ann, matrix], relationships: [actedIn] }
    expect(graphCellText('PATH', cell(path))).toBe(
      '(:Person {name: "Ann", born: 1964})-[:ACTED_IN {roles: ["Neo"]}]->(:Movie {title: "The Matrix", released: 1999})',
    )
  })

  test('a long node shows its first properties only', () => {
    const wide = {
      id: 'x',
      labels: ['A'],
      properties: Object.fromEntries(
        Array.from({ length: 10 }, (_, index) => [`p${index}`, index]),
      ),
    }

    expect(graphCellText('NODE', cell(wide))).toBe(
      '(:A {p0: 0, p1: 1, p2: 2, p3: 3, p4: 4, p5: 5, …})',
    )
  })

  test('a text value keeps its commas as they are', () => {
    const node = { id: 'x', labels: ['A'], properties: { note: 'a,b' } }

    expect(graphCellText('NODE', cell(node))).toBe('(:A {note: "a,b"})')
  })

  test('a different column and a value that is not valid keep their text', () => {
    expect(graphCellText('STRING', 'Ann')).toBeNull()
    expect(graphCellText('NODE', 'not json')).toBeNull()
    expect(graphCellText(null, cell(ann))).toBeNull()
  })
})

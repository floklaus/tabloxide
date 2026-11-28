import { describe, expect, test } from 'vitest'
import type { ChartTheme } from '../chart/chartTheme'
import type { Graph, GraphNode } from './graphModel'
import {
  categoriesOf,
  escapeHtml,
  graphOption,
  readGraphSettings,
  tooltipText,
} from './graphOption'

const THEME: ChartTheme = {
  background: '#ffffff',
  surface: '#f5f5f5',
  text: '#111111',
  textMuted: '#666666',
  border: '#dddddd',
  series: ['#c1', '#c2', '#c3', '#c4', '#c5', '#c6', '#c7', '#c8'],
  ramp: ['#000', '#fff'],
  font: 'sans-serif',
  isHighContrast: false,
}

const node = (id: string, label?: string, name = id): GraphNode => ({
  id,
  labels: label ? [label] : [],
  properties: { name },
})

function graph(nodes: GraphNode[]): Graph {
  return {
    nodes,
    relationships: [
      {
        id: 'r1',
        type: 'ACTED_IN',
        start: nodes[0].id,
        end: nodes[1].id,
        properties: {},
      },
    ],
    totalNodes: nodes.length,
    totalRelationships: 1,
    isTruncated: false,
  }
}

type Series = {
  type: string
  layout: string
  data: { id: string; name: string; category: number; itemStyle?: object }[]
  links: { source: string; target: string; value: string }[]
  categories: { name: string; itemStyle: { color: string } }[]
  label: { show: boolean }
  edgeLabel: { show: boolean }
}

function seriesOf(option: Record<string, unknown>): Series {
  return (option.series as Series[])[0]
}

describe('the categories of a graph', () => {
  test('each label has its colour in the sequence of the first node with it', () => {
    const categories = categoriesOf(
      [node('a', 'Movie'), node('b', 'Person'), node('c', 'Movie')],
      THEME,
    )

    expect(categories.names).toEqual(['Movie', 'Person'])
    expect(categories.colours).toEqual(['#c1', '#c2'])
    expect(categories.indexOf(node('x', 'Person'))).toBe(1)
  })

  test('more labels than colours share the category "Other" in grey', () => {
    const nodes = Array.from({ length: 10 }, (_, index) =>
      node(`n${index}`, `L${index}`),
    )

    const categories = categoriesOf(nodes, THEME)

    expect(categories.names).toEqual([
      'L0',
      'L1',
      'L2',
      'L3',
      'L4',
      'L5',
      'L6',
      'Other',
    ])
    expect(categories.colours[7]).toBe('#666666')
    expect(categories.indexOf(nodes[9])).toBe(7)
  })

  test('a node without a label is in the category "Other"', () => {
    const categories = categoriesOf([node('a', 'Movie'), node('b')], THEME)

    expect(categories.names).toEqual(['Movie', 'Other'])
    expect(categories.indexOf(node('b'))).toBe(1)
  })
})

describe('the option of the graph', () => {
  test('has the nodes, the relationships, and the layout of the settings', () => {
    const option = graphOption(
      graph([node('a', 'Person', 'Ann'), node('b', 'Movie', 'The Matrix')]),
      { layout: 'circular' },
      THEME,
      { canAnimate: false, summary: 'A graph.' },
    )

    const series = seriesOf(option)
    expect(series.type).toBe('graph')
    expect(series.layout).toBe('circular')
    expect(series.data.map((item) => item.name)).toEqual(['Ann', 'The Matrix'])
    expect(series.links).toEqual([
      expect.objectContaining({ source: 'a', target: 'b', value: 'ACTED_IN' }),
    ])
    expect(series.categories.map((item) => item.name)).toEqual([
      'Person',
      'Movie',
    ])
    expect(series.label.show).toBe(true)
    expect(series.edgeLabel.show).toBe(true)
    expect(option.animation).toBe(false)
  })

  test('a large graph hides the texts until the user points at a node', () => {
    const nodes = Array.from({ length: 200 }, (_, index) =>
      node(`n${index}`, 'Item'),
    )

    const series = seriesOf(
      graphOption(graph(nodes), { layout: 'force' }, THEME, {
        canAnimate: true,
        summary: '',
      }),
    )

    expect(series.label.show).toBe(false)
  })

  test('a selection has a ring and does not draw the graph again', () => {
    const series = seriesOf(
      graphOption(graph([node('a'), node('b')]), { layout: 'force' }, THEME, {
        canAnimate: false,
        summary: '',
      }),
    ) as Series & { selectedMode: string; select: { itemStyle: object } }

    expect(series.selectedMode).toBe('single')
    expect(series.select.itemStyle).toMatchObject({ borderColor: '#111111' })
    expect(series.data[1]).not.toHaveProperty('itemStyle')
  })
})

describe('the tooltip', () => {
  test('escapes the text of the database', () => {
    expect(escapeHtml('<img src=x onerror=alert(1)>&"\'')).toBe(
      '&lt;img src=x onerror=alert(1)&gt;&amp;&quot;&#39;',
    )
    const evil = node('a', '<b>Label</b>', '<script>x</script>')

    const text = tooltipText(evil)

    expect(text).not.toContain('<script>')
    expect(text).not.toContain('<b>Label')
    expect(text).toContain('&lt;script&gt;')
  })
})

describe('the settings of the graph view', () => {
  test('are the force layout without valid settings', () => {
    expect(readGraphSettings(undefined)).toEqual({ layout: 'force' })
    expect(readGraphSettings({ layout: 'tree' })).toEqual({ layout: 'force' })
    expect(readGraphSettings({ layout: 'circular' })).toEqual({
      layout: 'circular',
    })
  })
})

import type { ChartTheme } from '../chart/chartTheme'
import { caption, type Graph, type GraphNode } from './graphModel'

export type GraphLayout = 'force' | 'circular'

/** The settings of the graph view. */
export type GraphSettings = { layout: GraphLayout }

const DEFAULT_SETTINGS: GraphSettings = { layout: 'force' }

/** The largest graph that shows the names of all nodes. A larger graph shows a name on hover. */
const MAX_NODE_TEXTS = 150
/** The largest graph that shows the types of all relationships. */
const MAX_RELATIONSHIP_TEXTS = 60
/** The category of the labels that have no colour of their own. */
const OTHER = 'Other'
/** The diameter of a node in pixels. */
const NODE_SIZE = 26
/** The largest number of properties in the tooltip of a node. */
const MAX_TOOLTIP_PROPERTIES = 8

/** Reads the settings that the view stored. Settings that are not valid give the defaults. */
export function readGraphSettings(value: unknown): GraphSettings {
  const layout = (value as { layout?: unknown } | undefined)?.layout
  return layout === 'force' || layout === 'circular'
    ? { layout }
    : DEFAULT_SETTINGS
}

export type Categories = {
  names: string[]
  colours: string[]
  indexOf: (node: GraphNode) => number
}

/**
 * The colour categories of the nodes: one for each label, in the sequence of the
 * first node with the label. A label keeps its colour when nodes of other labels
 * go. More labels than colours share the grey category "Other".
 */
export function categoriesOf(
  nodes: GraphNode[],
  theme: ChartTheme,
): Categories {
  const labels: string[] = []
  let hasUnlabelled = false
  for (const node of nodes) {
    const label = node.labels[0]
    if (label === undefined) hasUnlabelled = true
    else if (!labels.includes(label)) labels.push(label)
  }
  const colours = theme.series
  const needsOther = labels.length > colours.length || hasUnlabelled
  const ownCount = needsOther
    ? Math.min(labels.length, colours.length - 1)
    : labels.length
  const own = labels.slice(0, ownCount)
  const names = needsOther ? [...own, OTHER] : own
  return {
    names,
    colours: names.map((name, index) =>
      name === OTHER && index === own.length ? theme.textMuted : colours[index],
    ),
    indexOf: (node) => {
      const index = own.indexOf(node.labels[0] ?? '')
      return index >= 0 ? index : own.length
    },
  }
}

/** Escapes a text for the HTML of a tooltip. The text comes from the database. */
export function escapeHtml(text: string): string {
  return text
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;')
}

/** The text of the tooltip of a node: its caption, its labels, and its first properties. */
export function tooltipText(node: GraphNode): string {
  const labels = node.labels.map((label) => `:${label}`).join('')
  const lines = Object.entries(node.properties)
    .slice(0, MAX_TOOLTIP_PROPERTIES)
    .map(([key, value]) => `${key}: ${JSON.stringify(value)}`)
  return [caption(node), labels, ...lines]
    .filter((line) => line !== '')
    .map(escapeHtml)
    .join('<br/>')
}

type Context = {
  canAnimate: boolean
  /** The text of the graph for a screen reader. */
  summary: string
}

/** The ECharts option of a graph. */
export function graphOption(
  graph: Graph,
  settings: GraphSettings,
  theme: ChartTheme,
  context: Context,
): Record<string, unknown> {
  const categories = categoriesOf(graph.nodes, theme)
  const nodesById = new Map(graph.nodes.map((node) => [node.id, node]))
  const data = graph.nodes.map((node) => ({
    id: node.id,
    name: caption(node),
    category: categories.indexOf(node),
  }))
  const links = graph.relationships.map((relationship) => ({
    id: relationship.id,
    source: relationship.start,
    target: relationship.end,
    value: relationship.type,
  }))
  return {
    backgroundColor: 'transparent',
    animation: context.canAnimate,
    textStyle: { fontFamily: theme.font, color: theme.text },
    aria: { enabled: true, label: { description: context.summary } },
    tooltip: {
      trigger: 'item',
      confine: true,
      backgroundColor: theme.surface,
      borderColor: theme.border,
      textStyle: { color: theme.text },
      formatter: (params: {
        dataType?: string
        data?: { id?: string; value?: string }
      }) => {
        if (params.dataType === 'edge')
          return escapeHtml(params.data?.value ?? '')
        const found = nodesById.get(params.data?.id ?? '')
        return found ? tooltipText(found) : ''
      },
    },
    series: [
      {
        type: 'graph',
        layout: settings.layout,
        // The legend is HTML above the canvas. The graph has the full canvas.
        left: 16,
        right: 16,
        top: 16,
        bottom: 16,
        roam: true,
        draggable: true,
        data,
        links,
        categories: categories.names.map((name, index) => ({
          name,
          itemStyle: { color: categories.colours[index] },
        })),
        symbolSize: NODE_SIZE,
        // A ring in the colour of the background keeps nodes apart where they touch.
        itemStyle: { borderColor: theme.background, borderWidth: 2 },
        label: {
          show: graph.nodes.length <= MAX_NODE_TEXTS,
          position: 'right',
          color: theme.text,
          formatter: '{b}',
        },
        edgeLabel: {
          show: graph.relationships.length <= MAX_RELATIONSHIP_TEXTS,
          color: theme.textMuted,
          fontSize: 11,
          formatter: (params: { data?: { value?: string } }) =>
            params.data?.value ?? '',
        },
        edgeSymbol: ['none', 'arrow'],
        edgeSymbolSize: 7,
        autoCurveness: true,
        lineStyle: { color: theme.textMuted, width: 1.5, opacity: 0.7 },
        emphasis: { focus: 'adjacency', label: { show: true } },
        // A selection does not draw the graph again, thus the nodes stay in place.
        // The selected node has a ring in the colour of the text.
        selectedMode: 'single',
        select: {
          itemStyle: { borderColor: theme.text, borderWidth: 3 },
          lineStyle: { color: theme.text, width: 3, opacity: 1 },
        },
        // A short distance keeps a small graph in a results pane of a few rows.
        force: { repulsion: 180, edgeLength: [70, 120], gravity: 0.1 },
        circular: { rotateLabel: false },
      },
    ],
  }
}

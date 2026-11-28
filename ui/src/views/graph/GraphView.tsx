import { useMemo, useState } from 'react'
import { useThemeStore } from '../../theme/themeStore'
import { readChartTheme } from '../chart/chartTheme'
import { EmptyState } from '../../view/ViewState'
import type { ViewProps } from '../viewTypes'
import { GraphCanvas, type GraphSelection } from './GraphCanvas'
import {
  caption,
  MAX_NODES,
  readGraph,
  type Graph,
  type GraphNode,
  type GraphRelationship,
  type Properties,
} from './graphModel'
import {
  categoriesOf,
  readGraphSettings,
  type GraphLayout,
} from './graphOption'

const numberFormat = new Intl.NumberFormat('en-US')

const LAYOUTS: { value: GraphLayout; label: string }[] = [
  { value: 'force', label: 'Force' },
  { value: 'circular', label: 'Circle' },
]

/** The number of rows in the list of nodes that shows at one time. */
const LIST_ROWS = 8

function count(value: number, one: string, many: string): string {
  return `${numberFormat.format(value)} ${value === 1 ? one : many}`
}

type LegendItem = { name: string; count: number; colour: string | null }

/**
 * The legend: each label with its colour and its number of nodes, then each
 * relationship type with its number. It is text, so a screen reader reads it.
 */
function legendItems(graph: Graph): LegendItem[] {
  const categories = categoriesOf(graph.nodes, readChartTheme())
  const items = new Map<string, LegendItem>()
  const add = (name: string, colour: string | null) => {
    const item = items.get(name) ?? { name, count: 0, colour }
    items.set(name, { ...item, count: item.count + 1 })
  }
  for (const node of graph.nodes) {
    const colour = categories.colours[categories.indexOf(node)]
    for (const label of node.labels) add(label, colour)
  }
  for (const relationship of graph.relationships) add(relationship.type, null)
  return [...items.values()]
}

/** The labels and the types with their numbers, for example "Person · 2, ACTED_IN · 1". */
function countsText(items: LegendItem[]): string {
  return items.map((item) => `${item.name} · ${item.count}`).join(', ')
}

/** Says which part of the result the graph shows. Returns `null` for all of it. */
function partText(props: ViewProps, graph: Graph): string | null {
  const parts: string[] = []
  if (graph.totalNodes > graph.nodes.length) {
    parts.push(
      `The graph shows the first ${numberFormat.format(MAX_NODES)} of ${numberFormat.format(graph.totalNodes)} nodes.`,
    )
  }
  if (graph.totalRelationships > graph.relationships.length) {
    parts.push(
      `The graph shows ${numberFormat.format(graph.relationships.length)} of ${numberFormat.format(graph.totalRelationships)} relationships.`,
    )
  }
  if (props.hasMore || !props.isComplete) {
    parts.push(
      `Graph of the first ${count(props.rows.length, 'row', 'rows')}. The result has more rows. Scroll in the Grid view to load more rows.`,
    )
  }
  return parts.length > 0 ? parts.join(' ') : null
}

function PropertyList({ properties }: { properties: Properties }) {
  const entries = Object.entries(properties)
  if (entries.length === 0)
    return <p className="graph__muted">No properties.</p>
  return (
    <dl className="graph__properties">
      {entries.map(([key, value]) => (
        <div key={key}>
          <dt>{key}</dt>
          <dd>{typeof value === 'string' ? value : JSON.stringify(value)}</dd>
        </div>
      ))}
    </dl>
  )
}

function NodeDetails({ node, graph }: { node: GraphNode; graph: Graph }) {
  const links = graph.relationships.filter(
    (relationship) =>
      relationship.start === node.id || relationship.end === node.id,
  ).length
  return (
    <>
      <h4 className="graph__title">{caption(node)}</h4>
      <p className="graph__code">
        {node.labels.length > 0
          ? node.labels.map((label) => `:${label}`).join('')
          : 'No label'}
      </p>
      {node.isEnd && (
        <p className="graph__muted">
          The result has only the id of this node. Return the node to see its
          labels and properties.
        </p>
      )}
      <p>{count(links, 'relationship', 'relationships')}</p>
      <PropertyList properties={node.properties} />
    </>
  )
}

function RelationshipDetails({
  relationship,
  graph,
}: {
  relationship: GraphRelationship
  graph: Graph
}) {
  const name = (id: string) => {
    const node = graph.nodes.find((item) => item.id === id)
    return node ? caption(node) : id
  }
  return (
    <>
      <h4 className="graph__title">Relationship</h4>
      <p className="graph__code">{`:${relationship.type}`}</p>
      <p>{`From ${name(relationship.start)} to ${name(relationship.end)}`}</p>
      <PropertyList properties={relationship.properties} />
    </>
  )
}

/**
 * The graph view of a result: the nodes and the relationships as a drawing. The
 * list of nodes is the keyboard path to each node. The grid has the same data as a
 * table.
 */
export function GraphView(props: ViewProps) {
  const { columns, rows, settings, onSettings } = props
  const graph = useMemo(() => readGraph(columns, rows), [columns, rows])
  const theme = useThemeStore((state) => state.theme)
  // The colours come from the theme, thus the legend changes with it.
  const legend = useMemo(() => {
    void theme
    return legendItems(graph)
  }, [graph, theme])
  const current = readGraphSettings(settings)
  const [selection, setSelection] = useState<GraphSelection | null>(null)

  if (graph.nodes.length === 0) {
    return (
      <div className="graph">
        <EmptyState text="The rows have no nodes and no relationships." />
      </div>
    )
  }

  const totals = `${count(graph.nodes.length, 'node', 'nodes')} and ${count(graph.relationships.length, 'relationship', 'relationships')}.`
  const counts = countsText(legend)
  const part = partText(props, graph)
  const summary = `Graph with ${totals} ${counts}. The Grid view has the same data as a table.`
  const node =
    selection?.kind === 'node'
      ? graph.nodes.find((item) => item.id === selection.id)
      : undefined
  const relationship =
    selection?.kind === 'relationship'
      ? graph.relationships.find((item) => item.id === selection.id)
      : undefined

  return (
    <div className="graph">
      <div className="graph__bar">
        <div className="graph__summary">
          <strong>{totals}</strong>
          <ul
            className="graph__legend"
            aria-label="Labels and relationship types"
          >
            {legend.map((item) => (
              <li key={item.name}>
                <span
                  className={item.colour ? 'graph__dot' : 'graph__line'}
                  style={item.colour ? { background: item.colour } : undefined}
                  aria-hidden="true"
                />
                {`${item.name} · ${numberFormat.format(item.count)}`}
              </li>
            ))}
          </ul>
          {part !== null && <span className="graph__part">{part}</span>}
        </div>
        <div
          className="view-switch"
          role="group"
          aria-label="Layout of the graph"
        >
          {LAYOUTS.map((layout) => (
            <button
              key={layout.value}
              type="button"
              className="button button--small"
              aria-pressed={current.layout === layout.value}
              onClick={() => onSettings({ layout: layout.value })}
            >
              {layout.label}
            </button>
          ))}
        </div>
      </div>
      <div className="graph__body">
        <GraphCanvas
          graph={graph}
          settings={current}
          summary={summary}
          selection={selection}
          onSelect={setSelection}
        />
        <section className="graph__panel" aria-label="Details">
          <label className="graph__list">
            <span className="chart__label">Nodes</span>
            <select
              aria-label="Nodes"
              size={Math.min(LIST_ROWS, Math.max(2, graph.nodes.length))}
              value={node?.id ?? ''}
              onChange={(event) =>
                setSelection({ kind: 'node', id: event.target.value })
              }
            >
              {graph.nodes.map((item) => (
                <option key={item.id} value={item.id}>
                  {item.labels.length > 0
                    ? `${caption(item)} (${item.labels.join(', ')})`
                    : caption(item)}
                </option>
              ))}
            </select>
          </label>
          {node && <NodeDetails node={node} graph={graph} />}
          {relationship && (
            <RelationshipDetails relationship={relationship} graph={graph} />
          )}
          {!node && !relationship && (
            <p className="graph__muted">
              Select a node in the graph or in the list.
            </p>
          )}
        </section>
      </div>
    </div>
  )
}

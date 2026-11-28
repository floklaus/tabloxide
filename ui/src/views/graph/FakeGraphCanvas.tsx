import type { ComponentProps } from 'react'
import { caption } from './graphModel'
import type { GraphCanvas as RealGraphCanvas } from './GraphCanvas'

/**
 * A replacement of the graph canvas for tests. jsdom has no canvas, thus ECharts
 * cannot draw. The replacement shows the nodes as buttons, so that a test can
 * select one as a click on the chart does.
 */
export function GraphCanvas(props: ComponentProps<typeof RealGraphCanvas>) {
  const { graph, settings, summary, selection, onSelect } = props
  return (
    <div>
      <div
        role="img"
        aria-label={summary}
        data-layout={settings.layout}
        data-nodes={graph.nodes.length}
        data-relationships={graph.relationships.length}
        data-selected={selection?.id ?? ''}
      />
      {graph.nodes.map((node) => (
        <button
          key={node.id}
          type="button"
          onClick={() => onSelect({ kind: 'node', id: node.id })}
        >
          {`Chart node ${caption(node)}`}
        </button>
      ))}
      {graph.relationships.map((relationship) => (
        <button
          key={relationship.id}
          type="button"
          onClick={() =>
            onSelect({ kind: 'relationship', id: relationship.id })
          }
        >
          {`Chart relationship ${relationship.type} ${relationship.id}`}
        </button>
      ))}
    </div>
  )
}

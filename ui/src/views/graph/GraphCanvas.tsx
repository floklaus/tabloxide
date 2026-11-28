import { useEffect, useMemo, useRef, useState } from 'react'
import { toMessage } from '../../lib/errors'
import { useThemeStore } from '../../theme/themeStore'
import { Loading, ViewError } from '../../view/ViewState'
import { readChartTheme } from '../chart/chartTheme'
import type { EChartsType } from '../chart/echartsSetup'
import type { Graph } from './graphModel'
import { graphOption, type GraphSettings } from './graphOption'

/** A node or a relationship that the user selected. */
export type GraphSelection = { kind: 'node' | 'relationship'; id: string }

type Props = {
  graph: Graph
  settings: GraphSettings
  /** The text of the graph for a screen reader. */
  summary: string
  selection: GraphSelection | null
  onSelect: (selection: GraphSelection | null) => void
}

const LESS_MOTION_QUERY = '(prefers-reduced-motion: reduce)'

type ClickParams = { dataType?: string; data?: { id?: string } }

/**
 * Draws a graph with ECharts. It loads the library when it mounts. A selection
 * changes only the selection state of the chart. Thus the nodes stay in place.
 */
export function GraphCanvas(props: Props) {
  const { graph, settings, summary, selection, onSelect } = props
  const hostRef = useRef<HTMLDivElement>(null)
  const instanceRef = useRef<EChartsType | null>(null)
  const onSelectRef = useRef(onSelect)
  const [isReady, setIsReady] = useState(false)
  const [loadError, setLoadError] = useState<string | null>(null)
  const theme = useThemeStore((state) => state.theme)

  useEffect(() => {
    onSelectRef.current = onSelect
  })

  useEffect(() => {
    let isDisposed = false
    let observer: ResizeObserver | null = null
    import('../chart/echartsSetup')
      .then(({ init }) => {
        const host = hostRef.current
        if (isDisposed || !host) return
        const instance = init(host, null, { renderer: 'canvas' })
        instanceRef.current = instance
        instance.on('click', (params: unknown) => {
          const { dataType, data } = params as ClickParams
          if (!data?.id) return
          onSelectRef.current({
            kind: dataType === 'edge' ? 'relationship' : 'node',
            id: data.id,
          })
        })
        // A click on the empty canvas ends the selection.
        instance.getZr().on('click', (event: { target?: unknown }) => {
          if (!event.target) onSelectRef.current(null)
        })
        observer = new ResizeObserver(() => instance.resize())
        observer.observe(host)
        setIsReady(true)
      })
      .catch((cause: unknown) => setLoadError(toMessage(cause)))
    return () => {
      isDisposed = true
      observer?.disconnect()
      instanceRef.current?.dispose()
      instanceRef.current = null
    }
  }, [])

  const built = useMemo(() => {
    void theme
    try {
      const context = {
        canAnimate: !(window.matchMedia?.(LESS_MOTION_QUERY).matches ?? false),
        summary,
      }
      return {
        option: graphOption(graph, settings, readChartTheme(), context),
        error: null,
      }
    } catch (cause) {
      return { option: null, error: toMessage(cause) }
    }
  }, [graph, settings, summary, theme])

  useEffect(() => {
    if (!isReady || built.option === null) return
    instanceRef.current?.setOption(built.option, { notMerge: true })
  }, [isReady, built])

  // A selection from the list of nodes selects the node in the chart too.
  useEffect(() => {
    const instance = instanceRef.current
    if (!isReady || !instance) return
    instance.dispatchAction({
      type: 'unselect',
      seriesIndex: 0,
      dataIndex: [...graph.nodes.keys()],
    })
    if (selection?.kind !== 'node') return
    const index = graph.nodes.findIndex((node) => node.id === selection.id)
    if (index >= 0) {
      instance.dispatchAction({
        type: 'select',
        seriesIndex: 0,
        dataIndex: index,
      })
    }
  }, [isReady, built, selection, graph.nodes])

  const error = loadError ?? built.error
  return (
    <div className="chart__canvas">
      {error !== null && (
        <ViewError title="The graph cannot show." detail={error} />
      )}
      {!isReady && error === null && <Loading text="Loading the graph…" />}
      <div
        ref={hostRef}
        className="chart__plot"
        role="img"
        aria-label={summary}
      />
    </div>
  )
}

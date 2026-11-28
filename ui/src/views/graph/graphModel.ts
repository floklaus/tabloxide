import type { Cell, Column, Row } from '../../results/gridModel'

/**
 * The graph of a result: the nodes and the relationships in its cells. A graph
 * connector writes them as JSON in a fixed form, refer to `connectors/neo4j`:
 *
 * - node: `{"id", "labels", "properties"}`
 * - relationship: `{"id", "type", "start", "end", "properties"}`
 * - path: `{"nodes": [...], "relationships": [...]}`
 */

export type Properties = Record<string, unknown>

export type GraphNode = {
  id: string
  labels: string[]
  properties: Properties
  /**
   * `true` for the end of a relationship whose node is not in the result. The
   * view knows only its id.
   */
  isEnd?: boolean
}

export type GraphRelationship = {
  id: string
  type: string
  start: string
  end: string
  properties: Properties
}

export type Graph = {
  nodes: GraphNode[]
  relationships: GraphRelationship[]
  /** The number of different nodes in the rows, also the nodes that the view leaves out. */
  totalNodes: number
  /** `true` if the view shows only a part of the nodes or of the relationships. */
  isTruncated: boolean
  /** The number of different relationships in the rows. */
  totalRelationships: number
}

/** The largest number of nodes that the view draws. More nodes are not readable. */
export const MAX_NODES = 500
/** The largest number of relationships. More make the force layout too slow. */
export const MAX_RELATIONSHIPS = 2000

/** The column types of a graph connector that have graph values. */
const GRAPH_TYPES = new Set(['NODE', 'RELATIONSHIP', 'PATH'])

/**
 * The score of the graph view. A graph result shows best as a graph. The chart
 * view can also give the score 1. Then the graph is first, because it is first in
 * the list of the registry.
 */
const GRAPH_SCORE = 1

/** The longest caption of a node, in characters. */
const MAX_CAPTION = 30
/** The properties that the text of a node in the grid shows. */
const MAX_CELL_PROPERTIES = 6
/** The longest text of a property value in the grid. */
const MAX_CELL_VALUE = 40

/** The properties that name a node, in sequence. */
const CAPTION_KEYS = ['name', 'title', 'caption', 'label', 'displayName']

/** `true` if the result has a column with nodes, relationships, or paths. */
export function isGraphResult(columns: Column[]): boolean {
  return columns.some((column) => GRAPH_TYPES.has(column.type_name ?? ''))
}

export function graphScore(columns: Column[]): number {
  return isGraphResult(columns) ? GRAPH_SCORE : 0
}

function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function hasKeys(value: Record<string, unknown>, keys: string[]): boolean {
  const own = Object.keys(value)
  return own.length === keys.length && keys.every((key) => key in value)
}

function isTextList(value: unknown): value is string[] {
  return Array.isArray(value) && value.every((item) => typeof item === 'string')
}

export function asNode(value: unknown): GraphNode | null {
  if (!isObject(value) || !hasKeys(value, ['id', 'labels', 'properties'])) {
    return null
  }
  const { id, labels, properties } = value
  if (typeof id !== 'string' || !isTextList(labels) || !isObject(properties)) {
    return null
  }
  return { id, labels, properties }
}

export function asRelationship(value: unknown): GraphRelationship | null {
  const keys = ['id', 'type', 'start', 'end', 'properties']
  if (!isObject(value) || !hasKeys(value, keys)) return null
  const { id, type, start, end, properties } = value
  const isValid =
    typeof id === 'string' &&
    typeof type === 'string' &&
    typeof start === 'string' &&
    typeof end === 'string' &&
    isObject(properties)
  return isValid ? { id, type, start, end, properties } : null
}

type Path = { nodes: GraphNode[]; relationships: GraphRelationship[] }

function asPath(value: unknown): Path | null {
  if (!isObject(value) || !hasKeys(value, ['nodes', 'relationships'])) {
    return null
  }
  const { nodes, relationships } = value
  if (!Array.isArray(nodes) || !Array.isArray(relationships)) return null
  const pathNodes = nodes.map(asNode)
  const pathRelationships = relationships.map(asRelationship)
  if (pathNodes.some((node) => node === null)) return null
  if (pathRelationships.some((item) => item === null)) return null
  return {
    nodes: pathNodes as GraphNode[],
    relationships: pathRelationships as GraphRelationship[],
  }
}

function parse(cell: Cell): unknown {
  if (cell === null) return undefined
  try {
    return JSON.parse(cell)
  } catch {
    return undefined
  }
}

/** Finds the graph values in a value: itself, the items of a list, a path. */
function collect(
  value: unknown,
  onNode: (node: GraphNode) => void,
  onRelationship: (relationship: GraphRelationship) => void,
): void {
  if (Array.isArray(value)) {
    for (const item of value) collect(item, onNode, onRelationship)
    return
  }
  const node = asNode(value)
  if (node) return onNode(node)
  const relationship = asRelationship(value)
  if (relationship) return onRelationship(relationship)
  const path = asPath(value)
  if (path) {
    path.nodes.forEach(onNode)
    path.relationships.forEach(onRelationship)
  }
}

/**
 * Reads the nodes and the relationships of the rows. Each one is in the graph one
 * time. The graph has a maximum of `MAX_NODES` nodes: the first nodes of the rows.
 */
export function readGraph(columns: Column[], rows: Row[]): Graph {
  const kept = new Map<string, GraphNode>()
  const seen = new Set<string>()
  const relationships = new Map<string, GraphRelationship>()
  const jsonColumns = columns
    .map((column, index) => ({ column, index }))
    .filter(({ column }) => column.kind === 'json')
    .map(({ index }) => index)
  const onNode = (node: GraphNode) => {
    seen.add(node.id)
    if (!kept.has(node.id) && kept.size < MAX_NODES) kept.set(node.id, node)
  }
  const onRelationship = (relationship: GraphRelationship) => {
    if (!relationships.has(relationship.id)) {
      relationships.set(relationship.id, relationship)
    }
  }
  for (const row of rows) {
    for (const index of jsonColumns) {
      collect(parse(row[index]), onNode, onRelationship)
    }
  }
  // A relationship needs both ends. An end that is not in the rows gets a node
  // without labels. An end that the limit left out removes the relationship.
  const shown: GraphRelationship[] = []
  for (const relationship of relationships.values()) {
    if (shown.length >= MAX_RELATIONSHIPS) break
    const ends = [relationship.start, relationship.end]
    if (ends.some((id) => seen.has(id) && !kept.has(id))) continue
    const missing = ends.filter((id) => !kept.has(id))
    if (kept.size + new Set(missing).size > MAX_NODES) continue
    for (const id of missing) {
      kept.set(id, { id, labels: [], properties: {}, isEnd: true })
    }
    shown.push(relationship)
  }
  const ends = [...kept.values()].filter((node) => node.isEnd).length
  return {
    nodes: [...kept.values()],
    relationships: shown,
    totalNodes: seen.size + ends,
    totalRelationships: relationships.size,
    isTruncated:
      seen.size > kept.size - ends || relationships.size > shown.length,
  }
}

function shorten(text: string, length: number): string {
  return text.length > length ? `${text.slice(0, length - 1)}…` : text
}

/** The name of a node in the graph: its name or its title, else its first label. */
export function caption(node: GraphNode): string {
  const named = CAPTION_KEYS.map((key) => node.properties[key]).find(
    (value) => typeof value === 'string' && value !== '',
  )
  const text = (named as string | undefined) ?? node.labels[0] ?? node.id
  return shorten(text, MAX_CAPTION)
}

/** A property value as Cypher writes it, for example `"Ann"` or `[1, 2]`. */
function valueText(value: unknown): string {
  const text = JSON.stringify(value) ?? 'null'
  // A list or a map gets a space after each comma. A text keeps its letters.
  const spaced =
    typeof value === 'string' ? text : text.replace(/,(?=\S)/g, ', ')
  return shorten(spaced, MAX_CELL_VALUE)
}

function propertiesText(properties: Properties): string {
  const entries = Object.entries(properties)
  if (entries.length === 0) return ''
  const shown = entries
    .slice(0, MAX_CELL_PROPERTIES)
    .map(([key, value]) => `${key}: ${valueText(value)}`)
  if (entries.length > MAX_CELL_PROPERTIES) shown.push('…')
  return ` {${shown.join(', ')}}`
}

function nodeText(node: GraphNode): string {
  const labels = node.labels.map((label) => `:${label}`).join('')
  return `(${labels}${propertiesText(node.properties)})`
}

function relationshipText(relationship: GraphRelationship): string {
  return `[:${relationship.type}${propertiesText(relationship.properties)}]`
}

function pathText(path: Path): string {
  let text = path.nodes[0] ? nodeText(path.nodes[0]) : ''
  path.relationships.forEach((relationship, index) => {
    const from = path.nodes[index]
    const to = path.nodes[index + 1]
    if (!to) return
    const isForward = relationship.start === from?.id
    const middle = relationshipText(relationship)
    text += isForward ? `-${middle}->` : `<-${middle}-`
    text += nodeText(to)
  })
  return text
}

/**
 * The text of a graph value in the grid, as Cypher writes a pattern. Returns `null`
 * for a column without graph values and for a value that is not valid. The grid
 * then shows the cell as it is.
 */
export function graphCellText(
  typeName: string | null,
  cell: string,
): string | null {
  if (typeName === null || !GRAPH_TYPES.has(typeName)) return null
  const value = parse(cell)
  const node = asNode(value)
  if (node) return nodeText(node)
  const relationship = asRelationship(value)
  if (relationship) return relationshipText(relationship)
  const path = asPath(value)
  return path ? pathText(path) : null
}

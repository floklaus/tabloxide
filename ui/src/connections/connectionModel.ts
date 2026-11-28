import type { Environment } from '../bindings'
import { engineLabel } from '../engines/engineStore'
import type { Status } from '../view/StatusMark'
import type { TestState } from './connectionStore'
import { isFileEngine, type ConnectionProfile } from './formModel'
import { environmentLabel } from './options'

/** The groups of the Connections view: the risky connections first. */
export const ENVIRONMENT_ORDER: Environment[] = [
  'production',
  'staging',
  'development',
]

/** The address of a connection, for example `PostgreSQL · db-prod.internal/shop`. */
export function connectionTarget(profile: ConnectionProfile): string {
  const engine = profile.engine ?? 'postgres'
  if (isFileEngine(engine))
    return `${engineLabel(engine)} · ${profile.database}`
  const server = profile.socket_path ?? profile.host
  return `${engineLabel(engine)} · ${server}/${profile.database}`
}

export type ConnectionStatus = {
  status: Status
  /** The state for the user and for a screen reader, for example "Connected". */
  label: string
  /** The second line of the row. */
  line: string
}

/** The status mark and the second line of a connection, from its last test. */
export function connectionStatus(
  profile: ConnectionProfile,
  test: TestState | undefined,
): ConnectionStatus {
  const engine = engineLabel(profile.engine ?? 'postgres')
  const target = connectionTarget(profile)
  switch (test?.status) {
    case undefined:
      return { status: 'neutral', label: 'Not tested', line: target }
    case 'testing':
      return { status: 'busy', label: 'Testing', line: `${engine} · testing…` }
    case 'connected':
      return {
        status: 'ok',
        label: 'Connected',
        line: target.replace(engine, `${engine} ${test.version}`),
      }
    case 'failed':
      return {
        status: 'error',
        label: 'Failed',
        line: `Failed: ${test.error.detail || test.error.advice}`,
      }
  }
}

export type ConnectionGroup = {
  environment: Environment
  label: string
  connections: ConnectionProfile[]
}

/** The tags of all connections, each one time, in alphabetical sequence. */
export function allTags(connections: ConnectionProfile[]): string[] {
  const byKey = new Map<string, string>()
  for (const profile of connections) {
    for (const tag of profile.tags ?? []) {
      if (!byKey.has(tag.toLowerCase())) byKey.set(tag.toLowerCase(), tag)
    }
  }
  return [...byKey.values()].sort((a, b) => a.localeCompare(b))
}

/**
 * `true` if the connection matches the filter text and has each selected tag. The
 * text can be in the name, the engine, the server, the database, or a tag.
 */
export function matchesFilter(
  profile: ConnectionProfile,
  filter: string,
  selectedTags: string[] = [],
): boolean {
  const text = filter.trim().toLowerCase()
  const tags = (profile.tags ?? []).map((tag) => tag.toLowerCase())
  const hasTags = selectedTags.every((tag) => tags.includes(tag.toLowerCase()))
  const hasText =
    !text ||
    profile.name.toLowerCase().includes(text) ||
    connectionTarget(profile).toLowerCase().includes(text) ||
    tags.some((tag) => tag.includes(text))
  return hasTags && hasText
}

/** The connections in groups by environment, Production first, each in name order. */
export function groupConnections(
  connections: ConnectionProfile[],
  filter: string,
  selectedTags: string[] = [],
): ConnectionGroup[] {
  const matches = connections.filter((profile) =>
    matchesFilter(profile, filter, selectedTags),
  )
  return ENVIRONMENT_ORDER.map((environment) => ({
    environment,
    label: environmentLabel(environment),
    connections: matches
      .filter((profile) => profile.environment === environment)
      .sort((a, b) => a.name.localeCompare(b.name)),
  })).filter((group) => group.connections.length > 0)
}

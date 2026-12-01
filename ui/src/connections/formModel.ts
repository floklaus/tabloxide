import { findEngine } from '../engines/engineStore'
import type {
  ConnectionProfile_Serialize,
  Engine,
  Environment,
  TlsMode,
  ValidationIssue,
} from '../bindings'

export type ConnectionProfile = ConnectionProfile_Serialize

export type SecretKind = 'keychain' | 'env-var' | 'none'

/** The form state. Number fields are text, so the user can type freely. */
export type ConnectionDraft = {
  id: string
  name: string
  engine: Engine
  environment: Environment
  host: string
  port: string
  database: string
  user: string
  tlsMode: TlsMode
  socketPath: string
  connectTimeoutSecs: string
  queryTimeoutSecs: string
  params: string
  secretKind: SecretKind
  envVarName: string
  readOnly: boolean
  /** MongoDB: the database that has the user. Empty means the database of the connection. */
  authSource: string
  /** MongoDB: the host is a DNS seed list (`mongodb+srv://`), as MongoDB Atlas uses. */
  isSrv: boolean
  /** The tags of the connection, in the sequence of the user. */
  tags: string[]
}

/** The engine with its own fields in the form. */
export const MONGODB: Engine = 'mongodb'
/**
 * InfluxDB 3 has a token and no user. The token is the secret of the connection,
 * and the connector has no extra parameters.
 */
export const INFLUXDB: Engine = 'influxdb'

/** The default database and the default user of a new Neo4j connection. */
const NEO4J_DEFAULTS = { engine: 'neo4j', database: 'neo4j', user: 'neo4j' }

/** MySQL: the database is optional, and the socket is a file. */
export const MYSQL: Engine = 'mysql'
/** SQL Server: the database is optional. Without it, the login opens its default database. */
export const SQLSERVER: Engine = 'sqlserver'

/** `true` if a connection of the engine can have no database. */
export function isDatabaseOptional(engine: Engine): boolean {
  return engine === MYSQL || engine === SQLSERVER
}

/** `true` if the secret of a connection of the engine is a token, without a user. */
export function hasToken(engine: Engine): boolean {
  return engine === INFLUXDB
}

/** `true` if the connector of the engine reads extra parameters. */
export function hasParams(engine: Engine): boolean {
  return engine !== INFLUXDB && engine !== MYSQL && engine !== SQLSERVER
}
const AUTH_SOURCE_PARAM = 'authSource'
const SRV_PARAM = 'srv'

/** The parameters that the MongoDB form shows in their own fields. */
function ownFieldParams(engine: Engine): string[] {
  return engine === MONGODB ? [AUTH_SOURCE_PARAM, SRV_PARAM] : []
}

export type DraftResult =
  | { ok: true; profile: ConnectionProfile }
  | { ok: false; issues: ValidationIssue[] }

function paramsToText(
  params: ConnectionProfile['params'],
  engine: Engine,
): string {
  const own = ownFieldParams(engine)
  return Object.entries(params ?? {})
    .filter(([name]) => !own.includes(name))
    .map(([name, value]) => `${name}=${value}`)
    .join('\n')
}

export function toDraft(profile: ConnectionProfile): ConnectionDraft {
  const engine = profile.engine ?? 'postgres'
  const params = profile.params ?? {}
  return {
    id: profile.id,
    name: profile.name,
    engine,
    environment: profile.environment,
    host: profile.host,
    port: String(profile.port),
    database: profile.database,
    user: profile.user ?? '',
    tlsMode: profile.tls_mode,
    socketPath: profile.socket_path ?? '',
    connectTimeoutSecs: String(profile.connect_timeout_secs),
    queryTimeoutSecs:
      profile.query_timeout_secs === undefined
        ? ''
        : String(profile.query_timeout_secs),
    params: paramsToText(profile.params, engine),
    secretKind: profile.secret.type,
    envVarName: profile.secret.type === 'env-var' ? profile.secret.name : '',
    readOnly: profile.read_only ?? false,
    authSource: engine === MONGODB ? (params[AUTH_SOURCE_PARAM] ?? '') : '',
    isSrv: engine === MONGODB && params[SRV_PARAM] === 'true',
    tags: profile.tags ?? [],
  }
}

function parseInteger(text: string): number | null {
  const trimmed = text.trim()
  return /^\d+$/.test(trimmed) ? Number(trimmed) : null
}

function parseParams(text: string): Record<string, string> | null {
  const lines = text
    .split('\n')
    .map((line) => line.trim())
    .filter((line) => line !== '')
  const pairs = lines.map((line) => {
    const index = line.indexOf('=')
    return index <= 0
      ? null
      : ([line.slice(0, index).trim(), line.slice(index + 1).trim()] as const)
  })
  if (pairs.some((pair) => pair === null)) return null
  return Object.fromEntries(pairs.filter((pair) => pair !== null))
}

function toSecret(draft: ConnectionDraft): ConnectionProfile['secret'] {
  switch (draft.secretKind) {
    case 'keychain':
      return { type: 'keychain' }
    case 'none':
      return { type: 'none' }
    case 'env-var':
      return { type: 'env-var', name: draft.envVarName.trim() }
  }
}

/** The settings of a server that a database file does not use. */
const FILE_ENGINE_DEFAULTS = {
  host: '',
  port: 5432,
  tls_mode: 'disable',
  connect_timeout_secs: 10,
  secret: { type: 'none' },
} as const

/** Returns `true` if the database of the engine is a file and not a server. */
export function isFileEngine(engine: Engine): boolean {
  return (
    findEngine(engine)?.info.capabilities.fileDatabase ?? engine === 'duckdb'
  )
}

/** Returns the port of a new connection of the engine. */
export function defaultPort(engine: Engine): number | null {
  return findEngine(engine)?.info.defaultPort ?? null
}

/**
 * Returns the draft for a different engine. A database file has no password. The
 * port changes to the port of the new engine if it was the port of the old engine.
 */
export function withEngine(
  draft: ConnectionDraft,
  engine: Engine,
): ConnectionDraft {
  const secretKind = isFileEngine(engine) ? 'none' : 'keychain'
  const oldPort = defaultPort(draft.engine)
  const newPort = defaultPort(engine)
  const hasDefaultPort =
    draft.port.trim() === '' ||
    oldPort === null ||
    draft.port === String(oldPort)
  const port = hasDefaultPort && newPort !== null ? String(newPort) : draft.port
  // Each Neo4j server has the database `neo4j` and the user `neo4j`.
  const isNeo4j = engine === NEO4J_DEFAULTS.engine
  const database =
    isNeo4j && draft.database.trim() === ''
      ? NEO4J_DEFAULTS.database
      : draft.database
  const user =
    isNeo4j && draft.user.trim() === '' ? NEO4J_DEFAULTS.user : draft.user
  return { ...draft, engine, secretKind, port, database, user }
}

/** Adds the parameters of the own fields of the engine. */
function withOwnFieldParams(
  draft: ConnectionDraft,
  params: Record<string, string>,
): Record<string, string> {
  if (draft.engine !== MONGODB) return params
  const own: Record<string, string> = {}
  if (draft.authSource.trim() !== '')
    own[AUTH_SOURCE_PARAM] = draft.authSource.trim()
  if (draft.isSrv) own[SRV_PARAM] = 'true'
  return { ...params, ...own }
}

/** Converts the form state of a database file to a profile. */
function toFileProfile(draft: ConnectionDraft): DraftResult {
  const queryTimeout =
    draft.queryTimeoutSecs.trim() === ''
      ? undefined
      : parseInteger(draft.queryTimeoutSecs)
  if (queryTimeout === null) {
    return {
      ok: false,
      issues: [
        {
          field: 'query_timeout_secs',
          message: 'Enter a number of seconds, or leave it empty.',
        },
      ],
    }
  }
  return {
    ok: true,
    profile: {
      ...FILE_ENGINE_DEFAULTS,
      id: draft.id,
      name: draft.name.trim(),
      engine: draft.engine,
      environment: draft.environment,
      database: draft.database.trim(),
      ...(queryTimeout === undefined
        ? {}
        : { query_timeout_secs: queryTimeout }),
      ...(draft.readOnly ? { read_only: true } : {}),
      ...(draft.tags.length > 0 ? { tags: draft.tags } : {}),
    },
  }
}

/**
 * Converts the form state to a profile. This function checks only what the form itself can
 * get wrong (numbers and the parameter syntax). The backend validates all other rules.
 */
export function toProfile(draft: ConnectionDraft): DraftResult {
  if (isFileEngine(draft.engine)) return toFileProfile(draft)
  const port = parseInteger(draft.port)
  const connectTimeout = parseInteger(draft.connectTimeoutSecs)
  const queryTimeout =
    draft.queryTimeoutSecs.trim() === ''
      ? undefined
      : parseInteger(draft.queryTimeoutSecs)
  // The form does not show the parameters of an engine without parameters. Thus
  // their text cannot stop a save.
  const params = hasParams(draft.engine) ? parseParams(draft.params) : {}

  const issues: ValidationIssue[] = [
    port === null ? { field: 'port', message: 'Enter a number.' } : null,
    connectTimeout === null
      ? { field: 'connect_timeout_secs', message: 'Enter a number of seconds.' }
      : null,
    queryTimeout === null
      ? {
          field: 'query_timeout_secs',
          message: 'Enter a number of seconds, or leave it empty.',
        }
      : null,
    params === null
      ? {
          field: 'params',
          message: 'Write one parameter on each line as name=value.',
        }
      : null,
  ].filter((issue) => issue !== null)

  if (
    issues.length > 0 ||
    port === null ||
    connectTimeout === null ||
    queryTimeout === null ||
    params === null
  ) {
    return { ok: false, issues }
  }

  const socketPath = draft.socketPath.trim()
  const allParams = withOwnFieldParams(draft, params)
  return {
    ok: true,
    profile: {
      id: draft.id,
      name: draft.name.trim(),
      engine: draft.engine,
      environment: draft.environment,
      host: draft.host.trim(),
      port,
      database: draft.database.trim(),
      user: hasToken(draft.engine) ? '' : draft.user.trim(),
      tls_mode: draft.tlsMode,
      connect_timeout_secs: connectTimeout,
      secret: toSecret(draft),
      ...(socketPath === '' ? {} : { socket_path: socketPath }),
      ...(queryTimeout === undefined
        ? {}
        : { query_timeout_secs: queryTimeout }),
      ...(Object.keys(allParams).length === 0 ? {} : { params: allParams }),
      ...(draft.readOnly ? { read_only: true } : {}),
      ...(draft.tags.length > 0 ? { tags: draft.tags } : {}),
    },
  }
}

/**
 * Adds the tags of `text` to `tags`: each part between two commas, without the
 * spaces at its ends. A tag that the list has already, also in other letter case,
 * is not added again.
 */
export function addTags(tags: string[], text: string): string[] {
  const result = [...tags]
  for (const part of text.split(',')) {
    const tag = part.trim()
    const isNew = !result.some(
      (item) => item.toLowerCase() === tag.toLowerCase(),
    )
    if (tag !== '' && isNew) result.push(tag)
  }
  return result
}

/** Returns the message for one field, or `undefined` if the field has no problem. */
export function issueFor(
  issues: ValidationIssue[],
  field: string,
): string | undefined {
  return issues.find((issue) => issue.field === field)?.message
}

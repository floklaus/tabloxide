import type {
  AiConnection_Deserialize,
  AiConnectionView_Serialize,
  ModelInfo_Serialize,
  ModelsResult_Serialize,
} from '../../src/bindings'

/** The time of the fake list of models: three minutes before the clock of the page. */
const FETCHED_AT_SECS = Date.parse('2026-11-26T14:27:00+01:00') / 1000

function model(
  id: string,
  name: string,
  context: number,
  output: number,
): ModelInfo_Serialize {
  return {
    id,
    display_name: name,
    created_at: null,
    context_tokens: context,
    max_output_tokens: output,
    features: {
      thinking: true,
      image_input: true,
      effort: id !== 'claude-haiku-4-5',
    },
  }
}

const M = 1_000_000
const MODELS: ModelInfo_Serialize[] = [
  model('claude-opus-5-5', 'Claude Opus 5.5', M, 128_000),
  model('claude-sonnet-5-5', 'Claude Sonnet 5.5', M, 128_000),
  model('claude-haiku-5-5', 'Claude Haiku 5.5', M, 128_000),
  model('claude-fable-5-2', 'Claude Fable 5.2', M, 128_000),
  model('claude-opus-5', 'Claude Opus 5', M, 128_000),
  model('claude-haiku-4-5', 'Claude Haiku 4.5', 200_000, 64_000),
  model('claude-fable-5-1', 'Claude Fable 5.1', M, 128_000),
  model('claude-sonnet-5', 'Claude Sonnet 5', M, 128_000),
  model('claude-fable-5', 'Claude Fable 5', M, 128_000),
  model('claude-opus-4-8', 'Claude Opus 4.8', M, 128_000),
  model('claude-opus-4-7', 'Claude Opus 4.7', M, 128_000),
  model('claude-opus-4-6', 'Claude Opus 4.6', M, 128_000),
  model('claude-sonnet-4-6', 'Claude Sonnet 4.6', M, 128_000),
  model('claude-test-preview', 'Claude Test Preview', 200_000, 32_000),
]

let nextNumber = 2
let connections: AiConnectionView_Serialize[] = [
  {
    connection: {
      id: 'anthropic',
      name: 'Claude',
      provider: 'anthropic',
      shown_models: MODELS.slice(0, 4).map((item) => item.id),
      default_model: 'claude-opus-5-5',
      show_new_models: false,
    },
    has_key: true,
    is_default: true,
  },
  {
    connection: {
      id: 'ai-1',
      name: 'Claude: team workspace',
      provider: 'anthropic',
      shown_models: [],
      default_model: null,
      show_new_models: true,
    },
    has_key: true,
    is_default: false,
  },
]

const READY: ModelsResult_Serialize = {
  status: 'ready',
  is_from_cache: true,
  list: {
    models: MODELS,
    fetched_at_secs: FETCHED_AT_SECS,
    new_ids: ['claude-sonnet-5-5'],
  },
}

const NOT_VALID: ModelsResult_Serialize = {
  status: 'failed',
  error: {
    kind: 'authentication',
    message:
      'The AI service returned an error: invalid x-api-key Check the API key in the AI connections.',
  },
  cached: null,
}

export function aiConnectionsLoad(): AiConnectionView_Serialize[] {
  return connections
}

export function aiConnectionSave(args: {
  connection: AiConnection_Deserialize
  makeDefault: boolean
}): AiConnectionView_Serialize[] {
  const id = args.connection.id || `ai-${nextNumber++}`
  const connection = {
    provider: 'anthropic' as const,
    shown_models: [],
    default_model: null,
    show_new_models: true,
    ...args.connection,
    id,
  }
  const isKnown = connections.some((view) => view.connection.id === id)
  connections = isKnown
    ? connections.map((view) =>
        view.connection.id === id ? { ...view, connection } : view,
      )
    : [...connections, { connection, has_key: true, is_default: false }]
  if (args.makeDefault || connections.length === 1) {
    connections = connections.map((view) => ({
      ...view,
      is_default: view.connection.id === id,
    }))
  }
  return connections
}

export function aiConnectionDelete(args: {
  id: string
}): AiConnectionView_Serialize[] {
  connections = connections.filter((view) => view.connection.id !== args.id)
  return connections
}

export function aiConnectionTest(args: {
  apiKey: string
}): ModelsResult_Serialize {
  return args.apiKey.startsWith('bad') ? NOT_VALID : READY
}

export function assistantModels(args: {
  connectionId: string
}): ModelsResult_Serialize {
  if (args.connectionId === 'ai-1') return NOT_VALID
  // A new connection gets its models from the first list, as in the backend.
  connections = connections.map((view) =>
    view.connection.id === args.connectionId &&
    view.connection.default_model === null
      ? {
          ...view,
          connection: {
            ...view.connection,
            shown_models: MODELS.slice(0, 4).map((item) => item.id),
            default_model: MODELS[0].id,
          },
        }
      : view,
  )
  return READY
}

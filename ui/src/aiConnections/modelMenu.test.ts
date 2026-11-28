import { describe, expect, test, vi } from 'vitest'
import type { MenuItem } from '../shell/menu/menuModel'
import type { ModelsState } from './aiConnectionStore'
import type { AiConnectionView, ModelInfo } from './aiTypes'
import {
  modelMenuItems,
  modelName,
  selectedModel,
  type ModelSource,
} from './modelMenu'

function model(id: string, name: string): ModelInfo {
  return {
    id,
    display_name: name,
    created_at: null,
    context_tokens: 1_000_000,
    max_output_tokens: 128_000,
    features: { thinking: true, image_input: true, effort: true },
  }
}

const READY: ModelsState = {
  status: 'ready',
  is_from_cache: true,
  list: {
    models: [
      model('claude-opus-5-5', 'Claude Opus 5.5'),
      model('claude-sonnet-5-5', 'Claude Sonnet 5.5'),
      model('claude-haiku-5-5', 'Claude Haiku 5.5'),
    ],
    fetched_at_secs: 1_800_000_000,
    new_ids: ['claude-sonnet-5-5'],
  },
}

function view(
  id: string,
  name: string,
  shown: string[],
  extra: Partial<AiConnectionView> = {},
): AiConnectionView {
  return {
    connection: {
      id,
      name,
      provider: 'anthropic',
      shown_models: shown,
      default_model: shown[0] ?? null,
      show_new_models: true,
    },
    has_key: true,
    is_default: false,
    ...extra,
  }
}

const CLAUDE = view(
  'anthropic',
  'Claude',
  // The stored sequence is not the sequence of the service.
  ['claude-opus-5-5', 'claude-haiku-5-5', 'claude-sonnet-5-5'],
  { is_default: true },
)
const TEAM = view('ai-1', 'Team', [])

const SOURCE: ModelSource = {
  connections: [CLAUDE, TEAM],
  models: {
    anthropic: READY,
    'ai-1': {
      status: 'failed',
      error: { kind: 'authentication', message: 'refused' },
      cached: null,
    },
  },
}

const actions = () => ({ select: vi.fn(), refresh: vi.fn(), manage: vi.fn() })

/** The items in a short text form: the kind, the label, and the marks. */
function lines(items: MenuItem[]): string[] {
  return items.map((item) => {
    if (item.kind === 'separator') return '---'
    if (item.kind === 'heading') return `# ${item.label}`
    if (item.kind === 'radio') {
      return [item.checked ? '(x)' : '( )', item.label, item.detail, item.aside]
        .filter(Boolean)
        .join(' | ')
    }
    if (item.kind === 'action') {
      return `${item.disabled ? 'note' : 'action'}: ${item.label}`
    }
    return item.label
  })
}

describe('the model of the next request', () => {
  test('is the default model of the default connection, if the conversation has no selection', () => {
    expect(selectedModel(SOURCE.connections, null)).toEqual({
      connection_id: 'anthropic',
      model: 'claude-opus-5-5',
    })
    expect(selectedModel([], null)).toBeNull()
  })

  test('is the selection of the conversation, while its connection exists', () => {
    const choice = { connection_id: 'ai-1', model: 'claude-haiku-5-5' }

    expect(selectedModel(SOURCE.connections, choice)).toEqual(choice)
    // The user removed the connection. The conversation uses the default again.
    expect(selectedModel([CLAUDE], choice)?.connection_id).toBe('anthropic')
  })

  test('shows the name of the service, or the identifier without a list of models', () => {
    const choice = { connection_id: 'anthropic', model: 'claude-haiku-5-5' }

    expect(modelName(SOURCE, choice)).toBe('Claude Haiku 5.5')
    expect(modelName({ ...SOURCE, models: {} }, choice)).toBe(
      'claude-haiku-5-5',
    )
    expect(modelName(SOURCE, null)).toBe('No model')
  })
})

describe('the model menu', () => {
  test('has the shown models of each connection, the newest first, and the two actions', () => {
    expect(lines(modelMenuItems(SOURCE, null, actions()))).toEqual([
      '# Claude',
      '(x) | Claude Opus 5.5 | 1M context · $4 / $20 | Default',
      '( ) | Claude Sonnet 5.5 | 1M context · $2 / $10 | New',
      '( ) | Claude Haiku 5.5 | 1M context · $0.10 / $0.50',
      '# Team',
      'note: The key is not valid. No models.',
      '---',
      'action: Get the lists again',
      'action: Manage AI connections…',
    ])
  })

  test('marks the selection of the conversation, and a selection sends the connection with the model', () => {
    const menu = actions()
    const choice = { connection_id: 'anthropic', model: 'claude-haiku-5-5' }

    const items = modelMenuItems(SOURCE, choice, menu)

    expect(lines(items)[1]).toMatch(/^\( \) \| Claude Opus 5.5/)
    expect(lines(items)[3]).toMatch(/^\(x\) \| Claude Haiku 5.5/)
    const sonnet = items[2]
    if (sonnet.kind === 'radio') sonnet.run()
    expect(menu.select).toHaveBeenCalledWith({
      connection_id: 'anthropic',
      model: 'claude-sonnet-5-5',
    })
  })

  test('tells why a connection has no models', () => {
    const noKey = view('ai-2', 'No key', ['m'], { has_key: false })
    const loading = view('ai-3', 'Loading', [])
    const empty = view('ai-4', 'Empty', [])
    const offline = view('ai-5', 'Offline', ['claude-opus-5-5'])
    const source: ModelSource = {
      connections: [noKey, loading, empty, offline],
      models: {
        'ai-3': { status: 'loading' },
        'ai-4': READY,
        'ai-5': { status: 'error', message: 'no network' },
      },
    }

    expect(lines(modelMenuItems(source, null, actions())).slice(0, 8)).toEqual([
      '# No key',
      'note: No API key. No models.',
      '# Loading',
      'note: Getting the list of models…',
      '# Empty',
      'note: No model shows. Select the models in the AI connections.',
      '# Offline',
      // Without a list, the stored models stay available by their identifiers.
      '( ) | claude-opus-5-5',
    ])
  })
})

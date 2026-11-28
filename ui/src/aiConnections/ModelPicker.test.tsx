import { render, screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { beforeEach, describe, expect, test, vi } from 'vitest'
import { createSession } from '../assistant/assistantSession'
import { SessionContext } from '../assistant/sessionContext'
import { commands } from '../bindings'
import { resetShellStore, useShellStore } from '../shell/shellStore'
import { resetAiConnectionStore } from './aiConnectionStore'
import type { AiConnectionView, ModelsResult } from './aiTypes'
import { ModelPicker } from './ModelPicker'

vi.mock('../bindings', async () =>
  (await import('../test/mockBindings')).createBindingsMock(),
)

const load = vi.mocked(commands.aiConnectionsLoad)
const models = vi.mocked(commands.assistantModels)

const CLAUDE: AiConnectionView = {
  connection: {
    id: 'anthropic',
    name: 'Claude',
    provider: 'anthropic',
    shown_models: ['claude-opus-5-5', 'claude-haiku-5-5'],
    default_model: 'claude-opus-5-5',
    show_new_models: true,
  },
  has_key: true,
  is_default: true,
}

const info = (id: string, name: string) => ({
  id,
  display_name: name,
  created_at: null,
  context_tokens: 1_000_000,
  max_output_tokens: 128_000,
  features: { thinking: true, image_input: true, effort: true },
})

const READY: ModelsResult = {
  status: 'ready',
  is_from_cache: true,
  list: {
    models: [
      info('claude-opus-5-5', 'Claude Opus 5.5'),
      info('claude-haiku-5-5', 'Claude Haiku 5.5'),
    ],
    fetched_at_secs: 1_800_000_000,
    new_ids: [],
  },
}

function renderPicker(connections = [CLAUDE]) {
  load.mockResolvedValue({ status: 'ok', data: connections })
  models.mockResolvedValue({ status: 'ok', data: READY })
  const session = createSession()
  render(
    <SessionContext.Provider value={session}>
      <ModelPicker />
    </SessionContext.Provider>,
  )
  return { user: userEvent.setup(), session }
}

beforeEach(() => {
  vi.clearAllMocks()
  resetShellStore()
  resetAiConnectionStore()
})

describe('ModelPicker', () => {
  test('shows the default model, and a selection applies to the conversation', async () => {
    const { user, session } = renderPicker()

    const button = await screen.findByRole('button', {
      name: 'Model: Claude Opus 5.5',
    })
    await user.click(button)
    expect(
      screen.getByRole('menuitemradio', { name: /Claude Opus 5.5/ }),
    ).toHaveAttribute('aria-checked', 'true')
    await user.click(
      screen.getByRole('menuitemradio', { name: /Claude Haiku 5.5/ }),
    )

    expect(session.getState().model).toEqual({
      connection_id: 'anthropic',
      model: 'claude-haiku-5-5',
    })
    expect(
      screen.getByRole('button', { name: 'Model: Claude Haiku 5.5' }),
    ).toBeInTheDocument()
  })

  test('a new conversation uses the default model again', async () => {
    const { session } = renderPicker()
    await screen.findByRole('button', { name: 'Model: Claude Opus 5.5' })

    session
      .getState()
      .setModel({ connection_id: 'anthropic', model: 'claude-haiku-5-5' })
    await screen.findByRole('button', { name: 'Model: Claude Haiku 5.5' })
    session.getState().clear()

    expect(
      await screen.findByRole('button', { name: 'Model: Claude Opus 5.5' }),
    ).toBeInTheDocument()
  })

  test('"Get the lists again" asks the service, and "Manage AI connections…" opens the dialog', async () => {
    const { user } = renderPicker()
    const button = await screen.findByRole('button', {
      name: 'Model: Claude Opus 5.5',
    })
    await waitFor(() => expect(models).toHaveBeenCalledWith('anthropic', false))

    await user.click(button)
    await user.click(
      screen.getByRole('menuitem', { name: 'Get the lists again' }),
    )
    await waitFor(() => expect(models).toHaveBeenCalledWith('anthropic', true))

    await user.click(button)
    await user.click(
      screen.getByRole('menuitem', { name: 'Manage AI connections…' }),
    )
    expect(useShellStore.getState().dialog).toBe('ai-connections')
  })

  test('without an AI connection, the picker does not show', async () => {
    renderPicker([])

    await waitFor(() => expect(load).toHaveBeenCalled())
    expect(screen.queryByRole('button', { name: /Model/ })).toBeNull()
  })
})

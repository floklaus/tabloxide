import { render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { beforeEach, describe, expect, test, vi } from 'vitest'
import { commands } from '../bindings'
import { resetAiConnectionStore } from './aiConnectionStore'
import { AiConnectionsDialog } from './AiConnectionsDialog'
import type { AiConnectionView, ModelInfo, ModelsResult } from './aiTypes'

vi.mock('../bindings', async () =>
  (await import('../test/mockBindings')).createBindingsMock(),
)

const load = vi.mocked(commands.aiConnectionsLoad)
const save = vi.mocked(commands.aiConnectionSave)
const remove = vi.mocked(commands.aiConnectionDelete)
const testKey = vi.mocked(commands.aiConnectionTest)
const models = vi.mocked(commands.assistantModels)

function model(number: number): ModelInfo {
  return {
    id: `model-${number}`,
    display_name: `Model ${number}`,
    created_at: null,
    context_tokens: 1_000_000,
    max_output_tokens: 128_000,
    features: { thinking: true, image_input: true, effort: true },
  }
}

/** A list of eight models. The newest one is `model-8`. */
const MODELS = [8, 7, 6, 5, 4, 3, 2, 1].map(model)

function ready(newIds: string[] = []): ModelsResult {
  return {
    status: 'ready',
    is_from_cache: true,
    list: { models: MODELS, fetched_at_secs: 1_800_000_000, new_ids: newIds },
  }
}

const NOT_VALID: ModelsResult = {
  status: 'failed',
  error: { kind: 'authentication', message: 'The service refused the key.' },
  cached: null,
}

const CLAUDE: AiConnectionView = {
  connection: {
    id: 'anthropic',
    name: 'Claude',
    provider: 'anthropic',
    shown_models: ['model-8', 'model-7'],
    default_model: 'model-8',
    show_new_models: false,
  },
  has_key: true,
  is_default: true,
}

const TEAM: AiConnectionView = {
  connection: {
    id: 'ai-1',
    name: 'Team',
    provider: 'anthropic',
    shown_models: [],
    default_model: null,
    show_new_models: true,
  },
  has_key: true,
  is_default: false,
}

const ok = <T,>(data: T) => ({ status: 'ok' as const, data })

function renderDialog(connections = [CLAUDE, TEAM], onClose = vi.fn()) {
  load.mockResolvedValue(ok(connections))
  models.mockImplementation(async (id) =>
    ok(id === 'ai-1' ? NOT_VALID : ready(['model-8'])),
  )
  render(<AiConnectionsDialog onClose={onClose} />)
  return { user: userEvent.setup(), onClose }
}

const detail = () => screen.findByRole('form', { name: 'Connection Claude' })

beforeEach(() => {
  vi.clearAllMocks()
  resetAiConnectionStore()
})

describe('AI connections', () => {
  test('lists the connections with their state, and shows the default connection', async () => {
    renderDialog()

    const list = await screen.findByRole('list', { name: 'AI connections' })
    const claude = await within(list).findByRole('button', { name: /^Claude/ })
    await waitFor(() => expect(claude).toHaveTextContent('Connected'))
    expect(claude).toHaveTextContent('Default')
    expect(claude).toHaveTextContent('Anthropic API · 8 models')
    expect(claude).toHaveAttribute('aria-current', 'true')
    // The mark of the service is before the name.
    expect(claude.querySelector('svg.brand-mark')).not.toBeNull()
    expect(
      within(list).getByRole('button', { name: /^Team/ }),
    ).toHaveTextContent('The key is not valid')
    expect(await detail()).toBeInTheDocument()
    // The application never gets a stored key from the backend.
    expect(screen.getByLabelText('API key of Anthropic')).toHaveValue('')
  })

  test('the table shows the newest models first, and the older ones on request', async () => {
    const { user } = renderDialog()
    const form = await detail()

    const rows = await within(form).findAllByRole('row')
    // One header row and the six newest models.
    expect(rows).toHaveLength(7)
    expect(rows[1]).toHaveTextContent('Model 8New')
    expect(rows[1]).toHaveTextContent('1M')
    expect(rows[1]).toHaveTextContent('Unknown')

    await user.click(
      within(form).getByRole('button', { name: 'Show 2 older models' }),
    )

    expect(within(form).getAllByRole('row')).toHaveLength(9)
  })

  test('the default model always shows', async () => {
    const { user } = renderDialog()
    const form = await detail()
    await within(form).findByRole('table')

    expect(within(form).getByLabelText('Show Model 8')).toBeDisabled()
    await user.click(within(form).getByLabelText('Default model: Model 5'))

    expect(within(form).getByLabelText('Show Model 5')).toBeChecked()
    expect(within(form).getByLabelText('Show Model 5')).toBeDisabled()
    expect(within(form).getByLabelText('Show Model 8')).toBeEnabled()
  })

  test('"Save" stores the name and the models, keeps the key, and closes the dialog', async () => {
    const { user, onClose } = renderDialog()
    save.mockResolvedValue(ok([CLAUDE, TEAM]))
    const form = await detail()
    await within(form).findByRole('table')

    await user.clear(within(form).getByLabelText('Name'))
    await user.type(within(form).getByLabelText('Name'), 'Work')
    await user.click(within(form).getByLabelText('Show Model 6'))
    await user.click(
      within(form).getByLabelText('Show new models automatically'),
    )
    await user.click(within(form).getByRole('button', { name: 'Save' }))

    await waitFor(() => expect(onClose).toHaveBeenCalled())
    expect(save).toHaveBeenCalledWith(
      {
        ...CLAUDE.connection,
        name: 'Work',
        shown_models: ['model-8', 'model-7', 'model-6'],
        show_new_models: true,
      },
      null,
      false,
    )
  })

  test('a new key goes to the service for a test, and "Save" stores it', async () => {
    const { user } = renderDialog()
    testKey.mockResolvedValue(ok(ready()))
    save.mockResolvedValue(ok([CLAUDE, TEAM]))
    const form = await detail()

    await user.type(
      within(form).getByLabelText('API key of Anthropic'),
      ' new-key ',
    )
    await user.click(
      within(form).getByRole('button', { name: 'Test the connection' }),
    )

    expect(
      await within(form).findByText(
        /The service accepts the new key. It has 8 models./,
      ),
    ).toBeInTheDocument()
    expect(testKey).toHaveBeenCalledWith('new-key')

    await user.click(within(form).getByRole('button', { name: 'Save' }))

    await waitFor(() =>
      expect(save).toHaveBeenCalledWith(CLAUDE.connection, 'new-key', false),
    )
    // A different key can have different models.
    await waitFor(() => expect(models).toHaveBeenCalledWith('anthropic', true))
  })

  test('without a new key, the test asks the service with the stored key', async () => {
    const { user } = renderDialog()
    const form = await detail()
    await within(form).findByRole('table')

    await user.click(
      within(form).getByRole('button', { name: 'Test the connection' }),
    )

    await waitFor(() => expect(models).toHaveBeenCalledWith('anthropic', true))
    expect(testKey).not.toHaveBeenCalled()
  })

  test('a different connection can become the default', async () => {
    const { user } = renderDialog()
    save.mockResolvedValue(ok([CLAUDE, TEAM]))
    await user.click(await screen.findByRole('button', { name: /^Team/ }))
    const form = await screen.findByRole('form', { name: 'Connection Team' })

    expect(await within(form).findByRole('alert')).toHaveTextContent(
      'The service refused the key.',
    )
    await user.click(
      within(form).getByLabelText('Use this connection for a new conversation'),
    )
    await user.click(within(form).getByRole('button', { name: 'Save' }))

    await waitFor(() =>
      expect(save).toHaveBeenCalledWith(TEAM.connection, null, true),
    )
  })

  test('"Remove" asks first, and removes the connection only after the confirmation', async () => {
    const { user } = renderDialog()
    remove.mockResolvedValue(ok([TEAM]))
    const form = await detail()

    await user.click(within(form).getByRole('button', { name: 'Remove' }))
    const question = within(form).getByRole('alertdialog', {
      name: 'Remove the connection',
    })
    expect(question).toHaveTextContent('This also removes its stored API key.')
    expect(remove).not.toHaveBeenCalled()

    await user.click(within(question).getByRole('button', { name: 'Keep' }))
    expect(within(form).queryByRole('alertdialog')).toBeNull()

    await user.click(within(form).getByRole('button', { name: 'Remove' }))
    await user.click(
      within(form).getByRole('button', { name: 'Remove the connection' }),
    )

    await waitFor(() => expect(remove).toHaveBeenCalledWith('anthropic'))
    expect(
      await screen.findByRole('form', { name: 'Connection Team' }),
    ).toBeInTheDocument()
  })

  test('without a connection, the dialog starts with the form for a new one', async () => {
    const { user } = renderDialog([])
    const form = await screen.findByRole('form', {
      name: 'Add an AI connection',
    })
    testKey.mockResolvedValue(ok(ready()))
    save.mockResolvedValue(ok([{ ...TEAM, is_default: true }]))

    expect(within(form).getByLabelText(/Anthropic \(Claude\)/)).toBeChecked()
    expect(within(form).getByRole('radio', { name: /Ollama/ })).toBeDisabled()

    await user.type(
      within(form).getByLabelText('API key of Anthropic'),
      'key-1',
    )
    await user.click(
      within(form).getByRole('button', { name: 'Test the connection' }),
    )
    expect(
      await within(form).findByText(
        /The service has 8 models. The application shows the 4 newest models./,
      ),
    ).toBeInTheDocument()

    await user.click(
      within(form).getByRole('button', { name: 'Add the connection' }),
    )

    await waitFor(() =>
      expect(save).toHaveBeenCalledWith(
        {
          id: '',
          name: 'Claude',
          provider: 'anthropic',
          shown_models: [],
          default_model: null,
          show_new_models: true,
        },
        'key-1',
        false,
      ),
    )
    // The first list of models sets the models of the new connection.
    await waitFor(() => expect(models).toHaveBeenCalledWith('ai-1', true))
  })

  test('an error of a save stays in the dialog', async () => {
    const { user, onClose } = renderDialog()
    save.mockResolvedValue({
      status: 'error',
      error: {
        kind: 'workspace',
        message: 'Enter a name for the AI connection.',
      },
    } as never)
    const form = await detail()

    await user.click(within(form).getByRole('button', { name: 'Save' }))

    expect(
      await within(form).findByText('Enter a name for the AI connection.'),
    ).toBeInTheDocument()
    expect(onClose).not.toHaveBeenCalled()
  })
})

import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { beforeEach, describe, expect, test, vi } from 'vitest'
import { commands } from '../bindings'
import { formatSql } from '../editor/formatSql'
import {
  DEFAULT_ENGINES,
  engineLabel,
  engineLanguage,
  serverLabel,
  useEngineStore,
} from '../engines/engineStore'
import { makeProfile, makeWorkspace } from '../test/fixtures'
import { useWorkspaceStore } from '../workspace/workspaceStore'
import { ConnectionForm } from './ConnectionForm'
import { toDraft, toProfile, withEngine } from './formModel'

vi.mock('../bindings', async () =>
  (await import('../test/mockBindings')).createBindingsMock(),
)
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn() }))

const connectionSave = vi.mocked(commands.connectionSave)
const initialWorkspaceState = useWorkspaceStore.getState()

const INFLUXDB_PROFILE = makeProfile({
  engine: 'influxdb',
  name: 'Sensors',
  host: 'localhost',
  port: 8181,
  database: 'sensors',
  user: undefined,
  tls_mode: 'disable',
})

/** The engine list when the InfluxDB connector is installed. */
const INSTALLED = DEFAULT_ENGINES.map((entry) =>
  entry.info.engine === 'influxdb'
    ? {
        ...entry,
        source: {
          type: 'installed' as const,
          version: '0.1.0',
          isOfficial: true,
          publisher: 'Tabloxide project',
        },
      }
    : entry,
)

function renderForm(profile = INFLUXDB_PROFILE, isNew = false) {
  const onClose = vi.fn()
  render(<ConnectionForm profile={profile} isNew={isNew} onClose={onClose} />)
  return { user: userEvent.setup(), onClose }
}

beforeEach(() => {
  vi.clearAllMocks()
  useWorkspaceStore.setState(initialWorkspaceState, true)
  useEngineStore.setState({ engines: INSTALLED, error: null })
  connectionSave.mockResolvedValue({
    status: 'ok',
    data: makeWorkspace([INFLUXDB_PROFILE]),
  })
})

describe('the engine InfluxDB', () => {
  test('is known before the engine list loads', () => {
    useEngineStore.setState({ engines: [], error: null })

    expect(engineLabel('influxdb')).toBe('InfluxDB 3')
    expect(engineLanguage('influxdb')).toBe('sql')
  })

  test('is an official connector to download', () => {
    const entry = DEFAULT_ENGINES.find(
      (item) => item.info.engine === 'influxdb',
    )

    expect(entry?.source.type).toBe('available')
    expect(entry?.info.defaultPort).toBe(8181)
  })

  test('shows the product and the version of the server after its name', () => {
    expect(serverLabel('influxdb', 'Core 3.12.3')).toBe(
      'InfluxDB 3 Core 3.12.3',
    )
  })

  test('has a formatter for its SQL', () => {
    const result = formatSql(
      "select room, avg(temp) from home where time >= now() - interval '1 hour' group by room",
      'influxdb',
      2,
    )

    expect(result.ok && result.text).toContain("interval '1 hour'")
  })
})

describe('the form of an InfluxDB connection', () => {
  test('has a token and no user', () => {
    renderForm()

    expect(screen.getByLabelText('Token')).toHaveAttribute('type', 'password')
    expect(screen.getByLabelText('Token source')).toBeInTheDocument()
    expect(screen.getByRole('option', { name: 'No token' })).toBeInTheDocument()
    expect(screen.queryByLabelText(/^User/)).toBeNull()
    expect(screen.queryByLabelText('Password')).toBeNull()
    expect(screen.queryByLabelText('Extra parameters')).toBeNull()
    expect(screen.getByLabelText('Database')).toHaveValue('sensors')
  })

  test('saves the token as the secret of the connection', async () => {
    const { user } = renderForm()

    await user.type(screen.getByLabelText('Token'), 'apiv3_abc')
    await user.click(screen.getByRole('button', { name: 'Save' }))

    expect(connectionSave).toHaveBeenCalledWith(
      expect.objectContaining({
        engine: 'influxdb',
        port: 8181,
        database: 'sensors',
        user: '',
      }),
      'apiv3_abc',
    )
  })

  test('a change of the engine to InfluxDB removes the user and sets the port', () => {
    const draft = withEngine(
      toDraft(makeProfile({ user: 'app_user' })),
      'influxdb',
    )

    const result = toProfile(draft)

    expect(draft.port).toBe('8181')
    expect(result.ok && result.profile).toMatchObject({
      engine: 'influxdb',
      port: 8181,
      user: '',
    })
  })
  test('a parameter text of a different engine does not stop the save', () => {
    const draft = {
      ...withEngine(toDraft(makeProfile()), 'influxdb'),
      params: 'not a parameter',
    }

    const result = toProfile(draft)

    expect(result.ok).toBe(true)
    expect(result.ok && result.profile.params).toBeUndefined()
  })
})

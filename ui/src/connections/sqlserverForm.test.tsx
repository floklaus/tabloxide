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

const SQLSERVER_PROFILE = makeProfile({
  engine: 'sqlserver',
  name: 'Sales',
  host: 'localhost',
  port: 1433,
  database: '',
  user: 'sa',
  tls_mode: 'require',
})

/** The engine list when the SQL Server connector is installed. */
const INSTALLED = DEFAULT_ENGINES.map((entry) =>
  entry.info.engine === 'sqlserver'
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

function renderForm(profile = SQLSERVER_PROFILE, isNew = false) {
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
    data: makeWorkspace([SQLSERVER_PROFILE]),
  })
})

describe('the engine SQL Server', () => {
  test('is known before the engine list loads', () => {
    useEngineStore.setState({ engines: [], error: null })

    expect(engineLabel('sqlserver')).toBe('SQL Server')
    expect(engineLanguage('sqlserver')).toBe('sql-tsql')
  })

  test('is an official connector to download', () => {
    const entry = DEFAULT_ENGINES.find(
      (item) => item.info.engine === 'sqlserver',
    )

    expect(entry?.source.type).toBe('available')
    expect(entry?.info.defaultPort).toBe(1433)
    expect(entry?.info.capabilities.unixSocket).toBe(false)
  })

  test('shows the product and the version of the server', () => {
    expect(serverLabel('sqlserver', 'SQL Server 2022 16.0.4325.4')).toContain(
      'SQL Server 2022 16.0.4325.4',
    )
  })

  test('has a formatter for its SQL', () => {
    const result = formatSql(
      'select top 5 [a b] from [dbo].[item]',
      'sqlserver',
      2,
    )

    expect(result.ok && result.text).toContain('[dbo].[item]')
  })
})

describe('the form of a SQL Server connection', () => {
  test('has an optional database, a login, and no socket or parameters', async () => {
    renderForm()

    expect(screen.getByLabelText('Database (optional)')).toHaveValue('')
    expect(screen.getByLabelText('User')).toHaveValue('sa')
    expect(screen.queryByLabelText('Extra parameters')).toBeNull()
    await userEvent.setup().click(screen.getByText('Advanced settings'))
    expect(screen.queryByLabelText(/^Socket/)).toBeNull()
  })

  test('saves the password as the secret of the connection', async () => {
    const { user } = renderForm()

    await user.type(screen.getByLabelText('Password'), 'Secret1!')
    await user.click(screen.getByRole('button', { name: 'Save' }))

    expect(connectionSave).toHaveBeenCalledWith(
      expect.objectContaining({
        engine: 'sqlserver',
        port: 1433,
        user: 'sa',
      }),
      'Secret1!',
    )
  })

  test('a change of the engine to SQL Server sets the port and drops the parameters', () => {
    const draft = {
      ...withEngine(toDraft(makeProfile({ user: 'app_user' })), 'sqlserver'),
      params: 'Encrypt=true',
    }

    const result = toProfile(draft)

    expect(draft.port).toBe('1433')
    expect(result.ok && result.profile.params).toBeUndefined()
  })
})

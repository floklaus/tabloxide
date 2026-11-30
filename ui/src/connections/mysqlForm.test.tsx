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

const MYSQL_PROFILE = makeProfile({
  engine: 'mysql',
  name: 'Shop',
  host: 'localhost',
  port: 3306,
  database: '',
  user: 'app',
  tls_mode: 'prefer',
})

/** The engine list when the MySQL connector is installed. */
const INSTALLED = DEFAULT_ENGINES.map((entry) =>
  entry.info.engine === 'mysql'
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

function renderForm(profile = MYSQL_PROFILE, isNew = false) {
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
    data: makeWorkspace([MYSQL_PROFILE]),
  })
})

describe('the engine MySQL', () => {
  test('is known before the engine list loads', () => {
    useEngineStore.setState({ engines: [], error: null })

    expect(engineLabel('mysql')).toBe('MySQL')
    expect(engineLanguage('mysql')).toBe('sql-mysql')
  })

  test('is an official connector to download', () => {
    const entry = DEFAULT_ENGINES.find((item) => item.info.engine === 'mysql')

    expect(entry?.source.type).toBe('available')
    expect(entry?.info.defaultPort).toBe(3306)
    expect(entry?.info.capabilities.unixSocket).toBe(true)
  })

  test('shows the product and the version of the server', () => {
    expect(serverLabel('mysql', 'MariaDB 11.4.2')).toContain('MariaDB 11.4.2')
  })

  test('has a formatter for its SQL', () => {
    const result = formatSql('select `a b` from `shop`.`item`', 'mysql', 2)

    expect(result.ok && result.text).toContain('`shop`.`item`')
  })
})

describe('the form of a MySQL connection', () => {
  test('has an optional database, a user, and no extra parameters', async () => {
    renderForm()

    expect(screen.getByLabelText('Database (optional)')).toHaveValue('')
    expect(screen.getByLabelText('User')).toHaveValue('app')
    expect(screen.getByLabelText('Password')).toHaveAttribute(
      'type',
      'password',
    )
    expect(screen.queryByLabelText('Extra parameters')).toBeNull()
    await userEvent.setup().click(screen.getByText('Advanced settings'))
    expect(screen.getByLabelText('Socket file')).toBeInTheDocument()
  })

  test('saves the password as the secret of the connection', async () => {
    const { user } = renderForm()

    await user.type(screen.getByLabelText('Password'), 'secret')
    await user.click(screen.getByRole('button', { name: 'Save' }))

    expect(connectionSave).toHaveBeenCalledWith(
      expect.objectContaining({
        engine: 'mysql',
        port: 3306,
        database: '',
        user: 'app',
      }),
      'secret',
    )
  })

  test('a change of the engine to MySQL sets the port and drops the parameters', () => {
    const draft = {
      ...withEngine(toDraft(makeProfile({ user: 'app_user' })), 'mysql'),
      params: 'sslmode=require',
    }

    const result = toProfile(draft)

    expect(draft.port).toBe('3306')
    expect(result.ok && result.profile).toMatchObject({
      engine: 'mysql',
      port: 3306,
      user: 'app_user',
    })
    expect(result.ok && result.profile.params).toBeUndefined()
  })
})

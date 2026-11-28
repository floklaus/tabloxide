import { render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { beforeEach, describe, expect, test, vi } from 'vitest'
import { commands } from '../bindings'
import { activeQueryStore, resetQueryStores } from '../query/queryStore'
import { resetShellStore, useShellStore } from '../shell/shellStore'
import { useTabsStore } from '../tabs/tabsStore'
import { makeProfile, makeWorkspace } from '../test/fixtures'
import { useWorkspaceStore } from '../workspace/workspaceStore'
import { ConnectionsDialog } from './ConnectionsDialog'
import { useConnectionStore } from './connectionStore'

vi.mock('../bindings', async () =>
  (await import('../test/mockBindings')).createBindingsMock(),
)
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn() }))

const initialWorkspaceState = useWorkspaceStore.getState()
const LOCAL = makeProfile()
const LIVE = makeProfile({
  id: 'id-2',
  name: 'Live',
  environment: 'production',
})

/** The dialog as the shell shows it: only while the store has it open. */
function Shown({ onClose }: { onClose: () => void }) {
  const dialog = useShellStore((state) => state.dialog)
  return dialog === 'connections' ? (
    <ConnectionsDialog onClose={onClose} />
  ) : null
}

function renderDialog(connections = [LOCAL, LIVE]) {
  useWorkspaceStore.setState({
    workspace: { ...makeWorkspace(connections), name: 'sql-project' },
  })
  useShellStore.getState().openDialog('connections')
  const onClose = vi.fn(() => useShellStore.getState().closeDialog())
  render(<Shown onClose={onClose} />)
  return { user: userEvent.setup(), onClose }
}

const item = (name: RegExp) => screen.getByRole('button', { name })

beforeEach(() => {
  vi.clearAllMocks()
  resetShellStore()
  resetQueryStores()
  useWorkspaceStore.setState(initialWorkspaceState, true)
  useConnectionStore.setState({ tests: {} })
  useTabsStore.getState().reset()
  useTabsStore.getState().newTab()
})

describe('Database connections', () => {
  test('lists the connections by environment, Production first, with the mark of the engine', () => {
    renderDialog()

    const lists = screen.getAllByRole('list')
    expect(lists.map((list) => list.getAttribute('aria-label'))).toEqual([
      'Production',
      'Development',
    ])
    const local = item(/^Local/)
    expect(local).toHaveTextContent('Not tested')
    expect(local.querySelector('svg.brand-mark')).not.toBeNull()
    // Without a connection of the tab, the first connection shows.
    expect(item(/^Live/)).toHaveAttribute('aria-current', 'true')
    expect(screen.getByRole('form', { name: 'Connection Live' })).toBeVisible()
  })

  test('the connection of the current tab has a mark and shows first', () => {
    const [tab] = useTabsStore.getState().tabs
    useTabsStore.getState().setConnection(tab.id, 'id-1')
    renderDialog()

    expect(item(/^Local/)).toHaveTextContent('This tab')
    expect(item(/^Local/)).toHaveAttribute('aria-current', 'true')
    expect(
      screen.getByRole('button', { name: 'Read the schema again' }),
    ).toBeEnabled()
    expect(
      screen.getByRole('button', { name: 'Disconnect the current tab' }),
    ).toBeDisabled()
  })

  test('a different connection shows its own form', async () => {
    const { user } = renderDialog()

    await user.click(item(/^Local/))

    const form = screen.getByRole('form', { name: 'Connection Local' })
    expect(within(form).getByLabelText('Name')).toHaveValue('Local')
    expect(screen.queryByRole('form', { name: 'Connection Live' })).toBeNull()
  })

  test('"Save" stores the connection and closes the dialog', async () => {
    const { user, onClose } = renderDialog()
    vi.mocked(commands.connectionSave).mockResolvedValue({
      status: 'ok',
      data: makeWorkspace([LOCAL, { ...LIVE, name: 'Shop' }]),
    })
    const form = screen.getByRole('form', { name: 'Connection Live' })

    await user.clear(within(form).getByLabelText('Name'))
    await user.type(within(form).getByLabelText('Name'), 'Shop')
    await user.click(within(form).getByRole('button', { name: 'Save' }))

    await waitFor(() => expect(onClose).toHaveBeenCalled())
    expect(commands.connectionSave).toHaveBeenCalledWith(
      { ...LIVE, name: 'Shop' },
      null,
    )
  })

  test('"Test" shows the state in the list and the cause of a failure', async () => {
    vi.mocked(commands.connectionTest).mockResolvedValue({
      status: 'ok',
      data: {
        status: 'failed',
        error: {
          kind: 'authentication',
          advice: 'Check the password.',
          detail: 'password refused',
        },
      },
    })
    const { user } = renderDialog()

    await user.click(screen.getByRole('button', { name: 'Test' }))

    await waitFor(() => expect(item(/^Live/)).toHaveTextContent('Failed'))
    expect(screen.getByRole('alert')).toHaveTextContent('password refused')
    expect(
      screen.getByRole('button', { name: 'Test again' }),
    ).toBeInTheDocument()
  })

  test('"Test all connections" tests each connection', async () => {
    vi.mocked(commands.connectionTest).mockResolvedValue({
      status: 'ok',
      data: { status: 'connected', server: { version: '17.2' } },
    })
    const { user } = renderDialog()

    await user.click(
      screen.getByRole('button', { name: 'Test all connections' }),
    )

    await waitFor(() =>
      expect(item(/^Local/)).toHaveTextContent('Connected · 17.2'),
    )
    expect(item(/^Live/)).toHaveTextContent('Connected · 17.2')
    expect(commands.connectionTest).toHaveBeenCalledTimes(2)
  })

  test('"Use in the current tab" sets the connection of the tab and closes the dialog', async () => {
    const { user, onClose } = renderDialog()

    await user.click(
      screen.getByRole('button', { name: 'Use in the current tab' }),
    )

    expect(useTabsStore.getState().tabs[0].connectionId).toBe('id-2')
    expect(onClose).toHaveBeenCalled()
  })

  test('"Disconnect the current tab" closes the session of the tab', async () => {
    const [tab] = useTabsStore.getState().tabs
    useTabsStore.getState().setConnection(tab.id, 'id-1')
    activeQueryStore().setState({
      session: { id: 7, connectionId: 'id-1', version: '17.2' },
    })
    const { user } = renderDialog()

    await user.click(
      screen.getByRole('button', { name: 'Disconnect the current tab' }),
    )

    expect(commands.sessionClose).toHaveBeenCalledWith(7)
  })

  test('"Duplicate" makes a copy of the connection', async () => {
    vi.mocked(commands.connectionDuplicate).mockResolvedValue({
      status: 'ok',
      data: makeWorkspace([
        LOCAL,
        LIVE,
        makeProfile({ id: 'id-3', name: 'Live (copy)' }),
      ]),
    })
    const { user } = renderDialog()

    await user.click(screen.getByRole('button', { name: 'Duplicate' }))

    expect(commands.connectionDuplicate).toHaveBeenCalledWith('id-2')
    expect(
      await screen.findByRole('button', { name: /^Live \(copy\)/ }),
    ).toBeVisible()
  })

  test('"Delete" asks first, and deletes only after the confirmation', async () => {
    vi.mocked(commands.connectionDelete).mockResolvedValue({
      status: 'ok',
      data: makeWorkspace([LOCAL]),
    })
    const { user } = renderDialog()

    await user.click(screen.getByRole('button', { name: 'Delete' }))
    const question = screen.getByRole('dialog', { name: 'Delete connection' })
    expect(question).toHaveTextContent('This also removes its stored password.')
    await user.click(within(question).getByRole('button', { name: 'Cancel' }))
    expect(commands.connectionDelete).not.toHaveBeenCalled()

    await user.click(screen.getByRole('button', { name: 'Delete' }))
    await user.click(
      within(
        screen.getByRole('dialog', { name: 'Delete connection' }),
      ).getByRole('button', { name: 'Delete' }),
    )

    await waitFor(() =>
      expect(commands.connectionDelete).toHaveBeenCalledWith('id-2'),
    )
    expect(
      await screen.findByRole('form', { name: 'Connection Local' }),
    ).toBeVisible()
  })

  test('"Add a connection" shows the form for a new connection, and the new connection shows after the save', async () => {
    const created = makeProfile({ id: 'id-9', name: '' })
    vi.mocked(commands.connectionTemplate).mockResolvedValue(created)
    vi.mocked(commands.connectionSave).mockResolvedValue({
      status: 'ok',
      data: makeWorkspace([LOCAL, LIVE, { ...created, name: 'Reports' }]),
    })
    const { user, onClose } = renderDialog()

    await user.click(screen.getByRole('button', { name: 'Add a connection' }))
    const form = await screen.findByRole('form', { name: 'New connection' })
    await user.type(within(form).getByLabelText('Name'), 'Reports')
    await user.click(within(form).getByRole('button', { name: 'Save' }))

    expect(
      await screen.findByRole('form', { name: 'Connection Reports' }),
    ).toBeVisible()
    expect(item(/^Reports/)).toHaveAttribute('aria-current', 'true')
    expect(onClose).not.toHaveBeenCalled()
  })

  test('"Cancel" in the form for a new connection shows the list again', async () => {
    vi.mocked(commands.connectionTemplate).mockResolvedValue(
      makeProfile({ id: 'id-9', name: '' }),
    )
    const { user, onClose } = renderDialog()

    await user.click(screen.getByRole('button', { name: 'Add a connection' }))
    const form = await screen.findByRole('form', { name: 'New connection' })
    await user.click(within(form).getByRole('button', { name: 'Cancel' }))

    expect(screen.getByRole('form', { name: 'Connection Live' })).toBeVisible()
    expect(onClose).not.toHaveBeenCalled()
  })

  test('without a connection, the dialog starts with the form for a new one', async () => {
    vi.mocked(commands.connectionTemplate).mockResolvedValue(
      makeProfile({ id: 'id-9', name: '' }),
    )
    const { user, onClose } = renderDialog([])

    const form = await screen.findByRole('form', { name: 'New connection' })
    expect(
      screen.queryByRole('button', { name: 'Test all connections' }),
    ).toBeNull()
    await user.click(within(form).getByRole('button', { name: 'Cancel' }))

    expect(onClose).toHaveBeenCalled()
  })

  test('the Escape key closes the dialog without a save', async () => {
    const { user, onClose } = renderDialog()

    await user.keyboard('{Escape}')

    expect(onClose).toHaveBeenCalled()
    expect(commands.connectionSave).not.toHaveBeenCalled()
  })
})

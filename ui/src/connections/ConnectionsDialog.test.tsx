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
    // The state is an icon with a tooltip, not a line of text.
    const mark = within(local).getByRole('img', { name: 'Not tested' })
    expect(mark.closest('[title]')).toHaveAttribute('title', 'Not tested')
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

    await waitFor(() =>
      expect(
        within(item(/^Live/)).getByRole('img', {
          name: 'Failed: password refused',
        }),
      ).toBeInTheDocument(),
    )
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
      expect(
        within(item(/^Local/)).getByRole('img', { name: 'Connected · 17.2' }),
      ).toBeInTheDocument(),
    )
    expect(
      within(item(/^Live/)).getByRole('img', { name: 'Connected · 17.2' }),
    ).toBeInTheDocument()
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

  test('a card shows the tags of its connection', () => {
    renderDialog([makeProfile({ tags: ['reporting', 'eu'] }), LIVE])

    const local = item(/^Local/)
    expect(
      within(local)
        .getAllByText(/reporting|eu/)
        .map((tag) => tag.textContent),
    ).toEqual(['reporting', 'eu'])
  })

  test('the filter finds connections by name, by server, and by tag', async () => {
    const reports = makeProfile({
      id: 'id-3',
      name: 'Reports',
      host: 'db.reports.internal',
      tags: ['reporting'],
    })
    const { user } = renderDialog([LOCAL, LIVE, reports])
    const filter = screen.getByRole('searchbox', {
      name: 'Filter the connections',
    })

    await user.type(filter, 'live')
    expect(screen.getAllByRole('listitem')).toHaveLength(1)
    expect(item(/^Live/)).toBeInTheDocument()

    await user.clear(filter)
    await user.type(filter, 'reports.internal')
    expect(item(/^Reports/)).toBeInTheDocument()
    expect(screen.queryByRole('button', { name: /^Live/ })).toBeNull()

    await user.clear(filter)
    await user.type(filter, 'REPORTING')
    expect(screen.getAllByRole('listitem')).toHaveLength(1)
  })

  test('a tag button shows only the connections with that tag', async () => {
    const { user } = renderDialog([
      makeProfile({ tags: ['reporting'] }),
      { ...LIVE, tags: ['billing'] },
    ])
    const tags = screen.getByRole('group', { name: 'Tags' })

    await user.click(within(tags).getByRole('button', { name: 'billing' }))

    expect(
      within(tags).getByRole('button', { name: 'billing' }),
    ).toHaveAttribute('aria-pressed', 'true')
    expect(screen.getAllByRole('listitem')).toHaveLength(1)
    expect(item(/^Live/)).toBeInTheDocument()
  })

  test('a filter without a match says so and clears', async () => {
    const { user } = renderDialog()

    await user.type(
      screen.getByRole('searchbox', { name: 'Filter the connections' }),
      'nothing like this',
    )
    expect(
      screen.getByText('No connection matches the filter.'),
    ).toBeInTheDocument()

    await user.click(screen.getByRole('button', { name: 'Clear the filter' }))

    expect(screen.getAllByRole('listitem')).toHaveLength(2)
  })

  test('the Escape key closes the dialog without a save', async () => {
    const { user, onClose } = renderDialog()

    await user.keyboard('{Escape}')

    expect(onClose).toHaveBeenCalled()
    expect(commands.connectionSave).not.toHaveBeenCalled()
  })
})

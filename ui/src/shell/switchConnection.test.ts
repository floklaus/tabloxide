import { beforeEach, describe, expect, test, vi } from 'vitest'
import { commands } from '../bindings'
import { resetQueryStores } from '../query/queryStore'
import { useTabsStore } from '../tabs/tabsStore'
import { makeProfile, makeWorkspace } from '../test/fixtures'
import { useWorkspaceStore } from '../workspace/workspaceStore'
import { switchConnection } from './commands'

vi.mock('../bindings', async () =>
  (await import('../test/mockBindings')).createBindingsMock(),
)

describe('switchConnection', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    resetQueryStores()
    useTabsStore.getState().reset()
    useWorkspaceStore.setState({
      workspace: makeWorkspace([makeProfile({ id: 'c1', name: 'Local' })]),
    })
  })

  test('sets the connection of the SQL tab and connects', async () => {
    // Arrange
    const tabId = useTabsStore.getState().newTab()

    // Act
    switchConnection('c1')

    // Assert
    const { tabs } = useTabsStore.getState()
    expect(tabs).toHaveLength(1)
    expect(tabs[0]).toMatchObject({ id: tabId, connectionId: 'c1' })
    await vi.waitFor(() =>
      expect(commands.sessionOpen).toHaveBeenCalledWith('c1'),
    )
  })

  test('opens a tab for the connection when the editor has no SQL tab', async () => {
    // Arrange: no tab.
    expect(useTabsStore.getState().tabs).toHaveLength(0)

    // Act
    switchConnection('c1')

    // Assert
    const { tabs, activeId } = useTabsStore.getState()
    expect(tabs).toHaveLength(1)
    expect(tabs[0].connectionId).toBe('c1')
    expect(activeId).toBe(tabs[0].id)
    await vi.waitFor(() =>
      expect(commands.sessionOpen).toHaveBeenCalledWith('c1'),
    )
  })

  test('does not open a tab for a disconnect when the editor has no SQL tab', () => {
    switchConnection(null)

    expect(useTabsStore.getState().tabs).toHaveLength(0)
    expect(commands.sessionOpen).not.toHaveBeenCalled()
  })
})

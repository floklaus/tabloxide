import { activeQueryStore } from '../query/queryStore'
import {
  activeConnection,
  readSchemaAgain,
  switchConnection,
} from '../shell/commands'
import type { MenuItem } from '../shell/menu/menuModel'
import { useShellStore } from '../shell/shellStore'
import { useTabsStore } from '../tabs/tabsStore'
import { useConnectionStore } from './connectionStore'
import type { ConnectionProfile } from './formModel'
import { ENVIRONMENT_OPTIONS } from './options'

/** Shows a connection in a detail tab of the editor area. */
export function showConnection(
  profile: ConnectionProfile,
  keep: boolean,
): void {
  useTabsStore
    .getState()
    .openDetail({ kind: 'connection', id: profile.id }, profile.name, keep)
}

/** The actions of a connection. The overflow and the context menu use them. */
export function connectionItems(
  profile: ConnectionProfile,
  onDelete: (profile: ConnectionProfile) => void,
): MenuItem[] {
  const { test, duplicate, save } = useConnectionStore.getState()
  // The session and the schema belong to the current tab. Thus their actions are
  // available only for the connection of that tab.
  const isCurrent = activeConnection()?.id === profile.id
  const isConnected =
    isCurrent && activeQueryStore().getState().session !== null
  return [
    {
      kind: 'action',
      label: 'Use in the current tab',
      shortcut: 'Enter',
      run: () => switchConnection(profile.id),
    },
    {
      kind: 'action',
      label: 'Disconnect the current tab',
      disabled: !isConnected,
      run: () => void activeQueryStore().getState().disconnect(),
    },
    {
      kind: 'action',
      label: 'Read the schema again',
      shortcut: 'F5',
      disabled: !isCurrent,
      run: readSchemaAgain,
    },
    { kind: 'separator' },
    {
      kind: 'action',
      label: 'Test',
      shortcut: 'Ctrl+Enter',
      run: () => void test(profile),
    },
    {
      kind: 'action',
      label: 'Edit…',
      shortcut: 'F2',
      run: () =>
        useShellStore.getState().editConnection({ profile, isNew: false }),
    },
    {
      kind: 'action',
      label: 'Duplicate',
      run: () => void duplicate(profile.id),
    },
    {
      kind: 'submenu',
      label: 'Set environment',
      items: ENVIRONMENT_OPTIONS.map(({ value, label }) => ({
        kind: 'radio',
        label,
        checked: profile.environment === value,
        run: () => void save({ ...profile, environment: value }, null),
      })),
    },
    { kind: 'separator' },
    {
      kind: 'action',
      label: 'Delete…',
      shortcut: 'Delete',
      run: () => onDelete(profile),
    },
  ]
}

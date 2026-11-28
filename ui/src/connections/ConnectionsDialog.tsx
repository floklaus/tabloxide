import { useEffect, useState } from 'react'
import { EngineLogo } from '../engines/BrandMark'
import { activeQueryStore } from '../query/queryStore'
import {
  activeConnection,
  newConnection,
  readSchemaAgain,
  switchConnection,
} from '../shell/commands'
import { Icon } from '../shell/icons'
import { useShellStore } from '../shell/shellStore'
import { useTabsStore } from '../tabs/tabsStore'
import { useWorkspaceStore } from '../workspace/workspaceStore'
import { ConfirmDialog } from './ConfirmDialog'
import { ConnectionForm } from './ConnectionForm'
import {
  connectionStatus,
  connectionTarget,
  groupConnections,
} from './connectionModel'
import { useConnectionStore, type TestState } from './connectionStore'
import type { ConnectionProfile } from './formModel'
import { Modal } from './Modal'
import { TestResult } from './TestResult'

type Props = { onClose: () => void }

const NO_CONNECTIONS: ConnectionProfile[] = []

/** The state of a connection in one short line, from its last test. */
function statusOf(
  profile: ConnectionProfile,
  test: TestState | undefined,
): { text: string; tone: 'ok' | 'error' | 'muted' } {
  const { status, label } = connectionStatus(profile, test)
  if (status === 'ok' && test?.status === 'connected') {
    return { text: `Connected · ${test.version}`, tone: 'ok' }
  }
  return { text: label, tone: status === 'error' ? 'error' : 'muted' }
}

/** The actions of a stored connection, above its form. */
function Tools({
  profile,
  isCurrent,
  onClose,
  onDelete,
}: {
  profile: ConnectionProfile
  /** `true` if the current tab uses the connection. */
  isCurrent: boolean
  onClose: () => void
  onDelete: () => void
}) {
  const test = useConnectionStore((state) => state.tests[profile.id])
  const { test: runTest, duplicate } = useConnectionStore.getState()
  // The session and the schema belong to the current tab.
  const isConnected =
    isCurrent && activeQueryStore().getState().session !== null
  return (
    <div className="connection-tools">
      <button
        type="button"
        className="button button--small"
        onClick={() => {
          switchConnection(profile.id)
          onClose()
        }}
      >
        Use in the current tab
      </button>
      <button
        type="button"
        className="button button--small"
        disabled={test?.status === 'testing'}
        onClick={() => void runTest(profile)}
      >
        {test ? 'Test again' : 'Test'}
      </button>
      <button
        type="button"
        className="button button--small"
        onClick={() => void duplicate(profile.id)}
      >
        Duplicate
      </button>
      {isCurrent && (
        <>
          <button
            type="button"
            className="button button--small"
            disabled={!isConnected}
            onClick={() => {
              void activeQueryStore().getState().disconnect()
              onClose()
            }}
          >
            Disconnect the current tab
          </button>
          <button
            type="button"
            className="button button--small"
            onClick={readSchemaAgain}
          >
            Read the schema again
          </button>
        </>
      )}
      <span className="modal__spacer" />
      <button
        type="button"
        className="link-button link-button--danger"
        onClick={onDelete}
      >
        Delete
      </button>
    </div>
  )
}

/**
 * The database connections of the workspace. The list is at the left side. The
 * right side shows the form of the selected connection, or the form for a new one.
 */
export function ConnectionsDialog({ onClose }: Props) {
  const connections = useWorkspaceStore(
    (state) => state.workspace?.connections ?? NO_CONNECTIONS,
  )
  const tests = useConnectionStore((state) => state.tests)
  const editing = useShellStore((state) => state.connectionEditing)
  const editConnection = useShellStore((state) => state.editConnection)
  // A different connection of the tab changes the mark "This tab".
  useTabsStore((state) => state.tabs)
  const currentId = activeConnection()?.id
  const [deleting, setDeleting] = useState<ConnectionProfile | null>(null)

  const groups = groupConnections(connections, '')
  const isAdding = editing?.isNew === true
  // Without a selection, the connection of the tab shows, or the first one of the list.
  const selected = isAdding
    ? undefined
    : (connections.find((profile) => profile.id === editing?.profile.id) ??
      connections.find((profile) => profile.id === currentId) ??
      groups[0]?.connections[0])
  const hasNone = connections.length === 0

  // Without a connection, the dialog starts with the form for a new one.
  useEffect(() => {
    if (hasNone && !isAdding) void newConnection()
  }, [hasNone, isAdding])

  const testAll = () => {
    for (const profile of connections) {
      void useConnectionStore.getState().test(profile)
    }
  }

  return (
    <Modal
      title="Database connections"
      onClose={onClose}
      isWide
      hasCloseButton
      className="modal--ai"
    >
      <div className="ai">
        <div className="ai__side">
          {groups.map((group) => (
            <div key={group.environment} className="ai__group">
              <p className="ai__group-head">
                <span className={`badge badge--${group.environment}`}>
                  {group.label}
                </span>
              </p>
              <ul className="ai__list" aria-label={group.label}>
                {group.connections.map((profile) => {
                  const status = statusOf(profile, tests[profile.id])
                  return (
                    <li key={profile.id}>
                      <button
                        type="button"
                        className="ai__item"
                        aria-current={
                          selected?.id === profile.id ? 'true' : undefined
                        }
                        onClick={() =>
                          editConnection({ profile, isNew: false })
                        }
                      >
                        <span className="ai__item-head">
                          <EngineLogo
                            engine={profile.engine ?? 'postgres'}
                            size={14}
                          />
                          <span className="ai__item-name">{profile.name}</span>
                          {profile.id === currentId && (
                            <span className="ai__default">This tab</span>
                          )}
                        </span>
                        <span className="ai__item-service">
                          {connectionTarget(profile)}
                        </span>
                        <span
                          className={`ai__status ai__status--${status.tone}`}
                        >
                          {status.tone === 'ok' && (
                            <Icon name="check" size={12} />
                          )}
                          {status.text}
                        </span>
                      </button>
                    </li>
                  )
                })}
              </ul>
            </div>
          ))}
          <button
            type="button"
            className="ai__add"
            aria-current={isAdding ? 'true' : undefined}
            onClick={() => void newConnection()}
          >
            <Icon name="plus" size={14} />
            Add a connection
          </button>
          {!hasNone && (
            <button type="button" className="link-button" onClick={testAll}>
              Test all connections
            </button>
          )}
          <p className="field__hint">
            A tab uses the connection that you select in the title bar, or with
            “Use in the current tab”.
          </p>
        </div>
        <div className="ai__main">
          {isAdding && editing && (
            <div className="ai-detail">
              <h3 className="ai-detail__title">Add a connection</h3>
              <ConnectionForm
                key={editing.profile.id}
                profile={editing.profile}
                isNew
                // The new connection shows in the list, with its form.
                onSaved={(profile) => editConnection({ profile, isNew: false })}
                // Without a connection, "Cancel" has no list to go back to.
                onClose={() => (hasNone ? onClose() : editConnection(null))}
              />
            </div>
          )}
          {selected && (
            <div className="ai-detail">
              <Tools
                profile={selected}
                isCurrent={selected.id === currentId}
                onClose={onClose}
                onDelete={() => setDeleting(selected)}
              />
              <TestResult state={tests[selected.id]} />
              <ConnectionForm
                // A different connection starts with its own values.
                key={selected.id}
                profile={selected}
                isNew={false}
                onClose={onClose}
              />
            </div>
          )}
        </div>
      </div>
      {deleting && (
        <ConfirmDialog
          title="Delete connection"
          message={`Delete the connection "${deleting.name}"? This also removes its stored password.`}
          confirmLabel="Delete"
          onConfirm={() => {
            void useConnectionStore.getState().remove(deleting.id)
            setDeleting(null)
            editConnection(null)
          }}
          onCancel={() => setDeleting(null)}
        />
      )}
    </Modal>
  )
}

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
  allTags,
  connectionStatus,
  connectionTarget,
  groupConnections,
} from './connectionModel'
import { useConnectionStore, type TestState } from './connectionStore'
import type { ConnectionProfile } from './formModel'
import { Modal } from './Modal'
import { TestResult } from './TestResult'
import { StatusMark, type Status } from '../view/StatusMark'

type Props = { onClose: () => void }

const NO_CONNECTIONS: ConnectionProfile[] = []

/** The state of a connection for the tooltip of its status mark, from its last test. */
function statusOf(
  profile: ConnectionProfile,
  test: TestState | undefined,
): { text: string; status: Status } {
  const { status, label } = connectionStatus(profile, test)
  if (test?.status === 'connected') {
    return { text: `Connected · ${test.version}`, status }
  }
  if (test?.status === 'failed') {
    return { text: `Failed: ${test.error.detail || test.error.advice}`, status }
  }
  return { text: label, status }
}

/** The filter of the list: a text field, and a button for each tag. */
function ListFilter({
  text,
  tags,
  selectedTags,
  onText,
  onTags,
}: {
  text: string
  tags: string[]
  selectedTags: string[]
  onText: (text: string) => void
  onTags: (tags: string[]) => void
}) {
  const toggle = (tag: string) =>
    onTags(
      selectedTags.includes(tag)
        ? selectedTags.filter((item) => item !== tag)
        : [...selectedTags, tag],
    )
  return (
    <div className="connection-filter">
      <input
        type="search"
        className="connection-filter__text"
        placeholder="Filter by name, server, or tag"
        aria-label="Filter the connections"
        value={text}
        onChange={(event) => onText(event.target.value)}
      />
      {tags.length > 0 && (
        <div className="connection-filter__tags" role="group" aria-label="Tags">
          {tags.map((tag) => (
            <button
              key={tag}
              type="button"
              className="tag tag--toggle"
              aria-pressed={selectedTags.includes(tag)}
              onClick={() => toggle(tag)}
            >
              {tag}
            </button>
          ))}
        </div>
      )}
    </div>
  )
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

  const [filterText, setFilterText] = useState('')
  const [filterTags, setFilterTags] = useState<string[]>([])
  const tagList = allTags(connections)
  // A tag that no connection has now does not filter the list.
  const activeTags = filterTags.filter((tag) => tagList.includes(tag))
  const groups = groupConnections(connections, filterText, activeTags)
  const isFiltered = filterText.trim() !== '' || activeTags.length > 0
  const clearFilter = () => {
    setFilterText('')
    setFilterTags([])
  }
  const isAdding = editing?.isNew === true
  // Without a selection, the connection of the tab shows, or the first one of the list.
  const selected = isAdding
    ? undefined
    : (connections.find((profile) => profile.id === editing?.profile.id) ??
      connections.find((profile) => profile.id === currentId) ??
      groups[0]?.connections[0] ??
      connections[0])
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
          {!hasNone && (
            <ListFilter
              text={filterText}
              tags={tagList}
              selectedTags={activeTags}
              onText={setFilterText}
              onTags={setFilterTags}
            />
          )}
          {isFiltered && groups.length === 0 && (
            <div className="connection-filter__empty">
              <p>No connection matches the filter.</p>
              <button
                type="button"
                className="link-button"
                onClick={clearFilter}
              >
                Clear the filter
              </button>
            </div>
          )}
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
                        className="ai__item ai__item--compact"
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
                          <span className="ai__item-status" title={status.text}>
                            <StatusMark
                              status={status.status}
                              label={status.text}
                            />
                          </span>
                        </span>
                        <span className="ai__item-service">
                          {connectionTarget(profile)}
                        </span>
                        {(profile.tags ?? []).length > 0 && (
                          <span className="ai__item-tags">
                            {(profile.tags ?? []).map((tag) => (
                              <span key={tag} className="tag tag--small">
                                {tag}
                              </span>
                            ))}
                          </span>
                        )}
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

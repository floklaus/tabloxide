import { useEffect, useState } from 'react'
import type { AiConnectionView } from './aiTypes'
import { Modal } from '../connections/Modal'
import { AiProviderLogo } from '../engines/BrandMark'
import { Icon } from '../shell/icons'
import { AddAiConnection } from './AddAiConnection'
import { AiConnectionDetail } from './AiConnectionDetail'
import {
  listOf,
  useAiConnectionStore,
  type ModelsState,
} from './aiConnectionStore'
import { countText } from './modelFormat'

type Props = {
  onClose: () => void
  /**
   * Shows the tab "AI assistant" of the preferences. Without it, the dialog is on
   * top of the preferences, and the path closes the dialog.
   */
  onShowPreferences?: () => void
}

/** The service of a connection and the number of its models, for the list. */
function serviceText(models: ModelsState | undefined): string {
  const list = listOf(models)
  return list
    ? `Anthropic API · ${countText(list.models.length, 'model', 'models')}`
    : 'Anthropic API · no model list'
}

/** The state of a connection in one short line. */
function statusOf(
  view: AiConnectionView,
  models: ModelsState | undefined,
): { text: string; tone: 'ok' | 'error' | 'muted' } {
  if (!view.has_key) return { text: 'No API key', tone: 'error' }
  if (models === undefined || models.status === 'loading') {
    return { text: 'Checking…', tone: 'muted' }
  }
  if (models.status === 'ready') return { text: 'Connected', tone: 'ok' }
  if (models.status === 'failed' && models.error.kind === 'authentication') {
    return { text: 'The key is not valid', tone: 'error' }
  }
  return { text: 'The service gave no model list', tone: 'error' }
}

/**
 * The AI connections of the user. The list is at the left side. The right side
 * shows the settings of the selected connection, or the form for a new one.
 */
export function AiConnectionsDialog({ onClose, onShowPreferences }: Props) {
  const connections = useAiConnectionStore((state) => state.connections)
  const models = useAiConnectionStore((state) => state.models)
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const [isAdding, setIsAdding] = useState(false)

  useEffect(() => {
    void useAiConnectionStore.getState().load()
  }, [])

  // Each connection with a key shows its state in the list. The stored list of
  // models is enough for this, if it is not older than one day.
  useEffect(() => {
    const store = useAiConnectionStore.getState()
    for (const view of connections ?? []) {
      if (view.has_key && store.models[view.connection.id] === undefined) {
        void store.loadModels(view.connection.id, false)
      }
    }
  }, [connections])

  const selected =
    connections?.find((view) => view.connection.id === selectedId) ??
    connections?.find((view) => view.is_default) ??
    connections?.[0]
  // Without a connection, the dialog starts with the form for a new one.
  const showsForm = isAdding || connections?.length === 0

  return (
    <Modal
      title="AI connections"
      onClose={onClose}
      isWide
      hasCloseButton
      className="modal--ai"
    >
      <p className="ai__path">
        <button
          type="button"
          className="link-button"
          onClick={onShowPreferences ?? onClose}
        >
          Preferences › AI assistant
        </button>
      </p>
      <div className="ai">
        <div className="ai__side">
          <ul className="ai__list" aria-label="AI connections">
            {(connections ?? []).map((view) => {
              const { id, name } = view.connection
              const status = statusOf(view, models[id])
              const isCurrent = !showsForm && selected?.connection.id === id
              return (
                <li key={id}>
                  <button
                    type="button"
                    className="ai__item"
                    aria-current={isCurrent ? 'true' : undefined}
                    onClick={() => {
                      setSelectedId(id)
                      setIsAdding(false)
                    }}
                  >
                    <span className="ai__item-head">
                      <AiProviderLogo
                        provider={view.connection.provider}
                        size={14}
                      />
                      <span className="ai__item-name">{name}</span>
                      {view.is_default && (
                        <span className="ai__default">Default</span>
                      )}
                    </span>
                    <span className="ai__item-service">
                      {serviceText(models[id])}
                    </span>
                    <span className={`ai__status ai__status--${status.tone}`}>
                      {status.tone === 'ok' && <Icon name="check" size={12} />}
                      {status.text}
                    </span>
                  </button>
                </li>
              )
            })}
          </ul>
          <button
            type="button"
            className="ai__add"
            aria-current={showsForm ? 'true' : undefined}
            onClick={() => setIsAdding(true)}
          >
            <Icon name="plus" size={14} />
            Add a connection
          </button>
          <p className="field__hint">
            A new conversation uses the default connection and its default
            model.
          </p>
        </div>
        <div className="ai__main">
          {connections === null && <p role="status">Loading…</p>}
          {connections !== null && showsForm && (
            <AddAiConnection
              onDone={(id) => {
                setIsAdding(false)
                if (id !== null) setSelectedId(id)
                // Without a connection, "Cancel" has no list to go back to.
                else if (connections.length === 0) onClose()
              }}
            />
          )}
          {!showsForm && selected && (
            <AiConnectionDetail
              // A different connection starts with its own values.
              key={selected.connection.id}
              view={selected}
              onClose={onClose}
            />
          )}
        </div>
      </div>
    </Modal>
  )
}

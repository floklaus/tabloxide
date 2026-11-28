import { useEffect, useState } from 'react'
import { useAiConnectionStore } from './aiConnectionStore'
import { AiConnectionsDialog } from './AiConnectionsDialog'

/**
 * The default AI connection in one sentence, and the button that opens the AI
 * connections. The Preferences dialog shows it on the tab "AI assistant".
 */
export function AiConnectionSummary() {
  const connections = useAiConnectionStore((state) => state.connections)
  const [isOpen, setIsOpen] = useState(false)

  useEffect(() => {
    void useAiConnectionStore.getState().load()
  }, [])

  const view = connections?.find((item) => item.is_default)
  return (
    <div className="ai-summary">
      <p role="status">
        {connections === null && 'Loading…'}
        {connections !== null &&
          !view &&
          'The application has no AI connection. Add a connection with an API key to use the assistant.'}
        {view && (
          <>
            Default connection: <strong>{view.connection.name}</strong>.{' '}
            {view.connection.default_model ? (
              <>
                Default model: <code>{view.connection.default_model}</code>.
              </>
            ) : (
              'The connection has no default model yet.'
            )}
            {!view.has_key && ' The connection has no API key.'}
          </>
        )}
      </p>
      <button type="button" className="button" onClick={() => setIsOpen(true)}>
        Manage AI connections…
      </button>
      {isOpen && (
        // The dialog opens on top of the preferences. Thus the changes of the
        // preferences that are not stored yet stay.
        <AiConnectionsDialog onClose={() => setIsOpen(false)} />
      )}
    </div>
  )
}

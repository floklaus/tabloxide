import { useEffect } from 'react'
import { useAiConnectionStore } from './aiConnectionStore'
import type { ModelSource } from './modelMenu'

/**
 * Loads the AI connections, and the list of models of each connection that has a
 * key. The stored list is enough, if it is not older than one day. Returns `null`
 * until the connections are there.
 */
export function useAiConnections(): ModelSource | null {
  const connections = useAiConnectionStore((state) => state.connections)
  const models = useAiConnectionStore((state) => state.models)

  useEffect(() => {
    void useAiConnectionStore.getState().load()
  }, [])

  useEffect(() => {
    const store = useAiConnectionStore.getState()
    for (const view of connections ?? []) {
      if (view.has_key && store.models[view.connection.id] === undefined) {
        void store.loadModels(view.connection.id, false)
      }
    }
  }, [connections])

  return connections === null ? null : { connections, models }
}

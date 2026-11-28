import { create } from 'zustand'
import { useAssistantStore } from '../assistant/assistantStore'
import { commands, type CommandError } from '../bindings'
import { toMessage } from '../lib/errors'
import type {
  AiConnection,
  AiConnectionView,
  ModelList,
  ModelsResult,
} from './aiTypes'

/** The list of models of one connection, or the state of its request. */
export type ModelsState =
  { status: 'loading' } | { status: 'error'; message: string } | ModelsResult

type AiConnectionState = {
  /** `null` until the first load ends. */
  connections: AiConnectionView[] | null
  /** The error of the last load, save, or removal. */
  error: string | null
  /** The models of each connection, by the identifier of the connection. */
  models: Record<string, ModelsState | undefined>

  load: () => Promise<void>
  /**
   * Adds a connection or changes one. `apiKey` replaces the stored key, and `null`
   * keeps it. Returns the identifier of the connection, or `null` after an error.
   */
  save: (
    connection: AiConnection,
    apiKey: string | null,
    makeDefault: boolean,
  ) => Promise<string | null>
  remove: (id: string) => Promise<void>
  /** Gets the models of a connection. `refresh` asks the service, not the stored list. */
  loadModels: (id: string, refresh: boolean) => Promise<void>
  /** Asks the service for the models of a key that is not stored yet. */
  test: (apiKey: string) => Promise<ModelsState>
}

type Result<T> =
  { status: 'ok'; data: T } | { status: 'error'; error: CommandError }

/** Runs a command and gives its data, or its error as a sentence. */
async function run<T>(
  command: () => Promise<Result<T>>,
): Promise<{ data: T } | { message: string }> {
  try {
    const result = await command()
    return result.status === 'ok'
      ? { data: result.data }
      : { message: result.error.message }
  } catch (error) {
    return { message: toMessage(error) }
  }
}

export const useAiConnectionStore = create<AiConnectionState>((set, get) => {
  /** Uses the connections that a command returned. The assistant must know if a key exists. */
  const apply = (connections: AiConnectionView[]) => {
    set({ connections, error: null })
    void useAssistantStore.getState().loadStatus()
  }
  const setModels = (id: string, state: ModelsState) =>
    set({ models: { ...get().models, [id]: state } })

  return {
    connections: null,
    error: null,
    models: {},

    load: async () => {
      const result = await run(() => commands.aiConnectionsLoad())
      if ('message' in result) set({ connections: [], error: result.message })
      else apply(result.data)
    },

    save: async (connection, apiKey, makeDefault) => {
      const before = new Set(
        (get().connections ?? []).map((view) => view.connection.id),
      )
      const result = await run(() =>
        commands.aiConnectionSave(connection, apiKey, makeDefault),
      )
      if ('message' in result) {
        set({ error: result.message })
        return null
      }
      apply(result.data)
      if (connection.id !== '') return connection.id
      // The store gave the new connection its identifier.
      const added = result.data.find((view) => !before.has(view.connection.id))
      return added?.connection.id ?? null
    },

    remove: async (id) => {
      const result = await run(() => commands.aiConnectionDelete(id))
      if ('message' in result) {
        set({ error: result.message })
        return
      }
      const { [id]: _removed, ...models } = get().models
      set({ models })
      apply(result.data)
    },

    loadModels: async (id, refresh) => {
      setModels(id, { status: 'loading' })
      const result = await run(() => commands.assistantModels(id, refresh))
      if ('message' in result) {
        setModels(id, { status: 'error', message: result.message })
        return
      }
      setModels(id, result.data)
      // A new list can change the shown models and the default model.
      const loaded = await run(() => commands.aiConnectionsLoad())
      if ('data' in loaded) apply(loaded.data)
    },

    test: async (apiKey) => {
      const result = await run(() => commands.aiConnectionTest(apiKey))
      return 'message' in result
        ? { status: 'error', message: result.message }
        : result.data
    },
  }
})

/** The list of models that a state has: the new list, or the last stored one. */
export function listOf(state: ModelsState | undefined): ModelList | null {
  if (state?.status === 'ready') return state.list
  if (state?.status === 'failed') return state.cached
  return null
}

/** Sets the store to its defaults. For tests. */
export function resetAiConnectionStore(): void {
  useAiConnectionStore.setState({ connections: null, error: null, models: {} })
}

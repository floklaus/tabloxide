import type { ModelChoice } from '../bindings'
import type { MenuItem } from '../shell/menu/menuModel'
import { listOf, type ModelsState } from './aiConnectionStore'
import type { AiConnectionView, ModelInfo } from './aiTypes'
import { modelSummary } from './modelFormat'

/** The AI connections with the state of their lists of models. */
export type ModelSource = {
  connections: AiConnectionView[]
  models: Record<string, ModelsState | undefined>
}

/** What the items of the model menu do. */
export type ModelMenuActions = {
  select: (choice: ModelChoice) => void
  /** Gets the list of models of each connection from the service again. */
  refresh: () => void
  /** Opens the AI connections. */
  manage: () => void
}

/**
 * Returns the connection and the model of the next request. `choice` is the model
 * that the user selected for the conversation. Without it, or if its connection
 * is gone, the request uses the default connection and its default model.
 */
export function selectedModel(
  connections: AiConnectionView[],
  choice: ModelChoice | null,
): ModelChoice | null {
  const isKnown =
    choice !== null &&
    connections.some((view) => view.connection.id === choice.connection_id)
  if (isKnown) return choice
  const view = connections.find((item) => item.is_default)
  const model = view?.connection.default_model
  return view && model ? { connection_id: view.connection.id, model } : null
}

function infoOf(
  source: ModelSource,
  choice: ModelChoice,
): ModelInfo | undefined {
  return listOf(source.models[choice.connection_id])?.models.find(
    (model) => model.id === choice.model,
  )
}

/** The name of a model for the user. Without a list of models, it is the identifier. */
export function modelName(
  source: ModelSource,
  choice: ModelChoice | null,
): string {
  if (choice === null) return 'No model'
  return infoOf(source, choice)?.display_name ?? choice.model
}

/** One item that tells why a connection has no models. The user cannot select it. */
function note(label: string): MenuItem {
  return { kind: 'action', label, disabled: true, run: () => {} }
}

function connectionItems(
  source: ModelSource,
  view: AiConnectionView,
  selected: ModelChoice | null,
  select: ModelMenuActions['select'],
): MenuItem[] {
  const { connection } = view
  const state = source.models[connection.id]
  const list = listOf(state)
  if (!view.has_key) return [note('No API key. No models.')]
  if (state?.status === 'failed' && list === null) {
    return [
      note(
        state.error.kind === 'authentication'
          ? 'The key is not valid. No models.'
          : 'The service gave no list of models.',
      ),
    ]
  }
  if (connection.shown_models.length === 0) {
    return [
      note(
        state === undefined || state.status === 'loading'
          ? 'Getting the list of models…'
          : 'No model shows. Select the models in the AI connections.',
      ),
    ]
  }
  // The newest model is first, as in the list of the service.
  const order = list?.models.map((model) => model.id) ?? []
  const position = (id: string) =>
    order.includes(id) ? order.indexOf(id) : order.length
  const ids = [...connection.shown_models].sort(
    (a, b) => position(a) - position(b),
  )
  return ids.map((id): MenuItem => {
    const choice = { connection_id: connection.id, model: id }
    const info = infoOf(source, choice)
    const isDefault = view.is_default && connection.default_model === id
    return {
      kind: 'radio',
      label: info?.display_name ?? id,
      detail: info ? modelSummary(info) : undefined,
      aside: isDefault
        ? 'Default'
        : list?.new_ids.includes(id)
          ? 'New'
          : undefined,
      checked:
        selected?.connection_id === connection.id && selected.model === id,
      run: () => select(choice),
    }
  })
}

/**
 * The items of the model menu of the assistant: the shown models of each AI
 * connection, and the actions for the lists and the connections.
 */
export function modelMenuItems(
  source: ModelSource,
  choice: ModelChoice | null,
  actions: ModelMenuActions,
): MenuItem[] {
  const selected = selectedModel(source.connections, choice)
  const groups = source.connections.flatMap((view): MenuItem[] => [
    { kind: 'heading', label: view.connection.name },
    ...connectionItems(source, view, selected, actions.select),
  ])
  return [
    ...groups,
    { kind: 'separator' },
    {
      kind: 'action',
      label: 'Get the lists again',
      disabled: !source.connections.some((view) => view.has_key),
      run: actions.refresh,
    },
    {
      kind: 'action',
      label: 'Manage AI connections…',
      run: actions.manage,
    },
  ]
}

import { useSession } from '../assistant/sessionContext'
import { Icon } from '../shell/icons'
import { MenuButton } from '../shell/menu/MenuButton'
import { useShellStore } from '../shell/shellStore'
import { useAiConnectionStore } from './aiConnectionStore'
import { modelMenuItems, modelName, selectedModel } from './modelMenu'
import { useAiConnections } from './useAiConnections'

/**
 * The model of the conversation, as a button with a menu. The menu has the shown
 * models of each AI connection. A selection applies to this conversation only. A
 * new conversation uses the default connection and its default model.
 */
export function ModelPicker() {
  const source = useAiConnections()
  const choice = useSession((state) => state.model)
  const setModel = useSession((state) => state.setModel)
  // Without a connection, the panel shows the field for the first API key.
  if (source === null || source.connections.length === 0) return null

  const name = modelName(source, selectedModel(source.connections, choice))
  const refresh = () => {
    const { loadModels } = useAiConnectionStore.getState()
    for (const view of source.connections) {
      if (view.has_key) void loadModels(view.connection.id, true)
    }
  }
  return (
    <MenuButton
      label={`Model: ${name}`}
      menuLabel="Model"
      className="button button--small assistant__model"
      isFloating
      items={() =>
        modelMenuItems(source, choice, {
          select: setModel,
          refresh,
          manage: () => useShellStore.getState().openDialog('ai-connections'),
        })
      }
    >
      <span className="assistant__model-name">{name}</span>
      <Icon name="chevron" size={12} />
    </MenuButton>
  )
}

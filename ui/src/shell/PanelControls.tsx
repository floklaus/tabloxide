import { Icon } from './icons'
import { canHide, useShellStore, type PanelId } from './shellStore'

/** The name of each panel in the labels of its buttons. */
const NAMES: Record<PanelId, string> = {
  sidebar: 'the side view',
  editor: 'the editor',
  results: 'the results',
  assistant: 'the assistant',
}

/** The shortcut that maximizes the panel with the focus, and restores the layout. */
export const MAXIMIZE_SHORTCUT = 'Ctrl+Shift+M'

/**
 * The two buttons at the end of the header of a panel: Maximize (or Restore) and
 * Hide. Each panel has the same buttons in the same place.
 */
export function PanelControls({ panel }: { panel: PanelId }) {
  const isMaximized = useShellStore((state) => state.maximized === panel)
  const isHideable = useShellStore((state) => canHide(state, panel))
  const name = NAMES[panel]
  const maximizeLabel = isMaximized ? 'Restore the panels' : `Maximize ${name}`
  return (
    <span className="panel-controls">
      <button
        type="button"
        className="icon-link"
        aria-label={maximizeLabel}
        aria-pressed={isMaximized}
        aria-keyshortcuts="Control+Shift+M"
        title={`${maximizeLabel} (${MAXIMIZE_SHORTCUT})`}
        onClick={() => useShellStore.getState().toggleMaximize(panel)}
      >
        <Icon name={isMaximized ? 'restore' : 'maximize'} size={16} />
      </button>
      <button
        type="button"
        className="icon-link"
        aria-label={`Hide ${name}`}
        title={
          isHideable
            ? `Hide ${name}`
            : `Hide ${name}: show the results in their own panel first`
        }
        disabled={!isHideable}
        onClick={() => useShellStore.getState().togglePanel(panel)}
      >
        <Icon name="hide" size={16} />
      </button>
    </span>
  )
}

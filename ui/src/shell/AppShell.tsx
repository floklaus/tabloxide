import {
  Group,
  Panel,
  Separator,
  useDefaultLayout,
} from 'react-resizable-panels'
import { useEffect, useId, useState } from 'react'
import { AssistantPanel } from '../assistant/AssistantPanel'
import { useAssistantStore } from '../assistant/assistantStore'
import { resetCatalogs } from '../completion/catalogCache'
import { useGitStore } from '../git/gitStore'
import { usePlanStore } from '../plan/planStore'
import { AiConnectionsDialog } from '../aiConnections/AiConnectionsDialog'
import { ConnectionsDialog } from '../connections/ConnectionsDialog'
import { PreferencesDialog } from '../preferences/PreferencesDialog'
import { usePreferencesStore } from '../preferences/preferencesStore'
import { QueryEditor } from '../query/QueryEditor'
import { resetQueryStores, useQuery } from '../query/queryStore'
import { RunConfirmDialog } from '../query/RunConfirmDialog'
import { PlanConfirmDialog } from '../plan/PlanConfirmDialog'
import { ResultsPane } from '../results/ResultsPane'
import { useResultsViewStore } from '../results/resultsViewStore'
import { useSchemaStore } from '../schema/schemaStore'
import { invalidateSnippets } from '../snippets/snippets'
import { persistTabs, useTabsStore } from '../tabs/tabsStore'
import { ShortcutsDialog } from '../help/ShortcutsDialog'
import { CloneDialog } from '../workspace/CloneDialog'
import { startWorkspaceWatch } from '../workspace/watch'
import { useWorkspaceStore } from '../workspace/workspaceStore'
import { buildCommands } from './commands'
import { Icon, Logo } from './icons'
import { LayoutEditor } from './layout/LayoutEditor'
import { MenuBar } from './menu/MenuBar'
import { buildMenus } from './menus'
import { CommandPalette } from './palette/CommandPalette'
import { applyDensity, applyZoom, useShellStore } from './shellStore'
import { handleShortcut } from './shortcuts'
import { useHistoryStore } from '../history/historyStore'
import { Sidebar } from './Sidebar'
import { handleAreaKey, rememberFocus } from './areas'
import { StatusBar } from './StatusBar'
import { BranchWidget, ConnectionWidget, ProjectWidget } from './TitleWidgets'
import { LeftToolStrip, RightToolStrip } from './ToolStrip'

const MAIN_LAYOUT_ID = 'tabloxide.layout.main'
const WORK_LAYOUT_ID = 'tabloxide.layout.work'

/** The messages of the workspace and of the tabs. */
function Banners() {
  const error = useWorkspaceStore((state) => state.error)
  const setError = useWorkspaceStore((state) => state.setError)
  const tabsError = useTabsStore((state) => state.error)
  const setTabsError = useTabsStore((state) => state.setError)
  return (
    <>
      {[
        { text: error, dismiss: () => setError(null) },
        { text: tabsError, dismiss: () => setTabsError(null) },
      ]
        .filter((banner) => banner.text)
        .map((banner) => (
          <div key={banner.text} className="banner" role="alert">
            <span>{banner.text}</span>
            <button
              type="button"
              className="link-button"
              onClick={banner.dismiss}
            >
              Dismiss
            </button>
          </div>
        ))}
    </>
  )
}

/** The dialogs that the menus, the palette, and the shortcuts open. */
function Dialogs() {
  const dialog = useShellStore((state) => state.dialog)
  const close = useShellStore((state) => state.closeDialog)
  return (
    <>
      <RunConfirmDialog />
      <PlanConfirmDialog />
      {dialog === 'preferences' && <PreferencesDialog onClose={close} />}
      {dialog === 'clone' && <CloneDialog onClose={close} />}
      {dialog === 'palette' && <CommandPalette />}
      {dialog === 'shortcuts' && <ShortcutsDialog onClose={close} />}
      {dialog === 'layout' && <LayoutEditor onClose={close} />}
      {dialog === 'connections' && <ConnectionsDialog onClose={close} />}
      {dialog === 'ai-connections' && (
        <AiConnectionsDialog
          onClose={close}
          onShowPreferences={() =>
            useShellStore.getState().openPreferences('assistant')
          }
        />
      )}
    </>
  )
}

function TitleBar() {
  const openDialog = useShellStore((state) => state.openDialog)
  return (
    <header className="title-bar">
      <Logo />
      <MenuBar buildMenus={buildMenus} />
      <span className="title-bar__divider" aria-hidden="true" />
      <ProjectWidget />
      <ConnectionWidget />
      <BranchWidget />
      <span className="title-bar__spacer" />
      <button
        type="button"
        className="palette-button"
        aria-keyshortcuts="Control+K"
        onClick={() => openDialog('palette')}
      >
        <Icon name="search" size={16} />
        <span className="palette-button__text">Search or run a command</span>
        <kbd className="palette-button__key">Ctrl+K</kbd>
      </button>
    </header>
  )
}

/**
 * The editor and the results as two tabs of one card. After a run, the results tab
 * opens. The two panes stay in the page, thus the editor keeps its state.
 */
function TabbedWork() {
  const [view, setView] = useState<'editor' | 'results'>('editor')
  const statements = useQuery((state) => state.statements)
  // A new result opens the results tab. React permits this state change in the render.
  const [seen, setSeen] = useState(statements)
  if (statements !== seen) {
    setSeen(statements)
    if (statements.length > 0) setView('results')
  }
  const tabs = [
    { id: 'editor', label: 'SQL editor' },
    { id: 'results', label: 'Results' },
  ] as const
  const baseId = useId()

  return (
    <div className="work-tabs">
      <div
        className="work-tabs__list"
        role="tablist"
        aria-label="Editor or results"
      >
        {tabs.map((tab) => (
          <button
            key={tab.id}
            type="button"
            role="tab"
            id={`${baseId}-${tab.id}`}
            aria-controls={`${baseId}-${tab.id}-panel`}
            aria-selected={view === tab.id}
            className="results__view"
            onClick={() => setView(tab.id)}
          >
            {tab.label}
          </button>
        ))}
      </div>
      {tabs.map((tab) => (
        <div
          key={tab.id}
          id={`${baseId}-${tab.id}-panel`}
          role="tabpanel"
          aria-labelledby={`${baseId}-${tab.id}`}
          className="work-tabs__panel"
          hidden={view !== tab.id}
        >
          {tab.id === 'editor' ? <QueryEditor /> : <ResultsPane />}
        </div>
      ))}
    </div>
  )
}

/** The panels of the shell and their containers, for the classes of the style sheet. */
type ShellPanel =
  'sidebar' | 'work' | 'column' | 'editor' | 'results' | 'assistant'

/**
 * Returns the class of a panel. The maximized panel gets `shell-panel--max`. The
 * style sheet then hides each panel that is not it and does not contain it. The
 * hidden panels stay in the page, so that they keep their state.
 */
function usePanelClass(): (panel: ShellPanel, state?: 'hidden' | '') => string {
  const maximized = useShellStore((state) => state.maximized)
  const position = useShellStore((state) => state.resultsPosition)
  // Results that are a tab of the editor card fill the window with that card.
  const target =
    maximized === 'results' && position === 'tab' ? 'editor' : maximized
  return (panel, state = '') =>
    [
      'shell-panel',
      `shell-panel--${panel}`,
      panel === target ? 'shell-panel--max' : '',
      state === 'hidden' ? 'shell-panel--hidden' : '',
    ]
      .filter(Boolean)
      .join(' ')
}

/** The column of the editor, with the results and the assistant below it if the layout says so. */
function EditorColumn() {
  const panels = useShellStore((state) => state.panels)
  const position = useShellStore((state) => state.resultsPosition)
  const assistantPlacement = useShellStore((state) => state.assistantPlacement)
  const editorSize = useShellStore((state) => state.editorSize)
  const showsTabs = panels.results && position === 'tab'
  const showsResults = panels.results && position === 'below'
  const showsAssistant =
    panels.assistant && assistantPlacement === 'below-editor'
  const panelClass = usePanelClass()
  const layout = useDefaultLayout({
    id: `${WORK_LAYOUT_ID}.column.${editorSize}`,
    panelIds: [
      'editor',
      ...(showsResults ? ['results'] : []),
      ...(showsAssistant ? ['assistant'] : []),
    ],
  })
  return (
    <Group
      key={editorSize}
      orientation="vertical"
      defaultLayout={layout.defaultLayout}
      onLayoutChanged={layout.onLayoutChanged}
    >
      <Panel
        id="editor"
        defaultSize={`${editorSize}%`}
        minSize="15%"
        className={panelClass('editor', panels.editor ? '' : 'hidden')}
      >
        {showsTabs ? <TabbedWork /> : <QueryEditor />}
      </Panel>
      {showsResults && (
        <>
          <Separator
            className={`separator${panels.editor ? '' : ' shell-panel--hidden'}`}
            aria-label="Resize the editor and the results"
          />
          <Panel id="results" minSize="15%" className={panelClass('results')}>
            <ResultsPane />
          </Panel>
        </>
      )}
      {showsAssistant && (
        <>
          <Separator
            className={`separator${panels.editor || showsResults ? '' : ' shell-panel--hidden'}`}
            aria-label="Resize the assistant"
          />
          <Panel
            id="assistant"
            minSize="15%"
            className={panelClass('assistant')}
          >
            <AssistantPanel />
          </Panel>
        </>
      )}
    </Group>
  )
}

/** The editor column, and the results beside it if the layout says so. */
function Work() {
  const showsBeside = useShellStore(
    (state) => state.panels.results && state.resultsPosition === 'beside',
  )
  // Without the editor and without an assistant below it, the column is empty.
  const editorHidden = useShellStore(
    (state) =>
      !state.panels.editor &&
      !(state.panels.assistant && state.assistantPlacement === 'below-editor'),
  )
  const panelClass = usePanelClass()
  const layout = useDefaultLayout({
    id: `${WORK_LAYOUT_ID}.beside`,
    panelIds: showsBeside ? ['column', 'results'] : ['column'],
  })
  if (!showsBeside) return <EditorColumn />
  return (
    <Group
      orientation="horizontal"
      defaultLayout={layout.defaultLayout}
      onLayoutChanged={layout.onLayoutChanged}
    >
      <Panel
        id="column"
        defaultSize="55%"
        minSize="25%"
        className={panelClass('column', editorHidden ? 'hidden' : '')}
      >
        <EditorColumn />
      </Panel>
      <Separator
        className={`separator${editorHidden ? ' shell-panel--hidden' : ''}`}
        aria-label="Resize the editor and the results"
      />
      <Panel id="results" minSize="20%" className={panelClass('results')}>
        <ResultsPane />
      </Panel>
    </Group>
  )
}

/** Loads the data of the workspace, and resets it when the workspace closes. */
function useWorkspaceLifetime() {
  useEffect(() => {
    void usePreferencesStore.getState().load()
    void useTabsStore.getState().load()
    // The branch widget of the title bar needs the Git state.
    void useGitStore.getState().refresh()
    const stopPersist = persistTabs()
    // Without the watch, the application shows external changes only after a refresh.
    void startWorkspaceWatch().then((message) => {
      if (message) useWorkspaceStore.getState().setError(message)
    })
    return () => {
      stopPersist()
      useTabsStore.getState().reset()
      resetQueryStores()
      resetCatalogs()
      invalidateSnippets()
      usePlanStore.getState().reset()
      useSchemaStore.getState().reset()
      useHistoryStore.getState().reset()
      useGitStore.getState().reset()
      useAssistantStore.getState().reset()
      useResultsViewStore.getState().setView('results')
      useShellStore.getState().closeDialog()
      useShellStore.getState().editConnection(null)
    }
  }, [])

  useEffect(() => {
    applyZoom(useShellStore.getState().zoom)
    applyDensity(useShellStore.getState().density)
    const onKeyDown = (event: KeyboardEvent) => {
      handleAreaKey(event)
      handleShortcut(event, buildCommands())
    }
    window.addEventListener('keydown', onKeyDown)
    document.addEventListener('focusin', rememberFocus)
    return () => {
      window.removeEventListener('keydown', onKeyDown)
      document.removeEventListener('focusin', rememberFocus)
    }
  }, [])
}

function SidebarPanel({ side }: { side: 'left' | 'right' }) {
  const width = useShellStore((state) => state.sidebarWidth)
  const panelClass = usePanelClass()
  const separator = (
    <Separator className="separator" aria-label="Resize the sidebar" />
  )
  return (
    <>
      {side === 'right' && separator}
      <Panel
        id="sidebar"
        defaultSize={`${width}px`}
        minSize="160px"
        className={panelClass('sidebar')}
      >
        <Sidebar />
      </Panel>
      {side === 'left' && separator}
    </>
  )
}

export function AppShell() {
  const panels = useShellStore((state) => state.panels)
  const side = useShellStore((state) => state.sidebarSide)
  const sidebarWidth = useShellStore((state) => state.sidebarWidth)
  const assistantPlacement = useShellStore((state) => state.assistantPlacement)
  const showsAssistant = panels.assistant && assistantPlacement === 'right'
  const maximized = useShellStore((state) => state.maximized)
  const panelClass = usePanelClass()
  const mainLayout = useDefaultLayout({
    id: `${MAIN_LAYOUT_ID}.${sidebarWidth}`,
    panelIds: [
      ...(panels.sidebar && side === 'left' ? ['sidebar'] : []),
      'work',
      ...(showsAssistant ? ['assistant'] : []),
      ...(panels.sidebar && side === 'right' ? ['sidebar'] : []),
    ],
  })
  useWorkspaceLifetime()

  return (
    <div className="app-shell">
      <TitleBar />
      <Banners />
      <Dialogs />
      <div className="app-shell__body" data-maximized={maximized ?? undefined}>
        <LeftToolStrip />
        <Group
          key={sidebarWidth}
          className="app-shell__panes"
          orientation="horizontal"
          defaultLayout={mainLayout.defaultLayout}
          onLayoutChanged={mainLayout.onLayoutChanged}
        >
          {panels.sidebar && side === 'left' && <SidebarPanel side="left" />}
          <Panel id="work" minSize="30%" className={panelClass('work')}>
            <Work />
          </Panel>
          {showsAssistant && (
            <>
              <Separator
                className="separator"
                aria-label="Resize the assistant"
              />
              <Panel
                id="assistant"
                defaultSize="28%"
                minSize="15%"
                className={panelClass('assistant')}
              >
                <AssistantPanel />
              </Panel>
            </>
          )}
          {panels.sidebar && side === 'right' && <SidebarPanel side="right" />}
        </Group>
        <RightToolStrip />
      </div>
      {panels.statusBar && <StatusBar />}
    </div>
  )
}

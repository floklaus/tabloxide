import { save } from '@tauri-apps/plugin-dialog'
import { useStore } from 'zustand'
import { createStore, type StoreApi } from 'zustand/vanilla'
import {
  commands,
  type CommandError,
  type ConnectError,
  type QueryError_Serialize,
  type RunTarget,
  type StatementReport_Serialize,
} from '../bindings'
import { invalidateCatalog } from '../completion/catalogCache'
import { useEngineStore } from '../engines/engineStore'
import { toMessage } from '../lib/errors'
import { sqlTabIdOf, useTabsStore } from '../tabs/tabsStore'
import { countText } from '../lib/countText'
import type { EditSession } from '../results/editing/editActions'

export type StatementReport = StatementReport_Serialize
export type QueryError = QueryError_Serialize

/** The grid stops the fetch at this number of rows. The rows are in the memory of the UI. */
export const MAX_LOADED_ROWS = 100_000

export type Session = { id: number; connectionId: string; version: string }

export type ConnectState =
  | { status: 'idle' }
  | { status: 'connecting' }
  | { status: 'failed'; error: ConnectError }

export type RunState = 'idle' | 'running' | 'cancelling'

/** Why the application stopped the fetch of a result before its end. */
export type StopReason =
  'user' | 'row-limit' | 'export' | 'assistant' | 'plan' | 'edit'

type OpenResult = { resultId: number; index: number }

export type QueryState = {
  session: Session | null
  connectState: ConnectState
  /** The script text of the last run. The statement ranges refer to this text. */
  ranSql: string
  runState: RunState
  statements: StatementReport[]
  /** Index of the statement that the results pane shows. */
  selected: number
  /** The result that has more rows on the server. */
  open: OpenResult | null
  isFetching: boolean
  fetchError: QueryError | null
  stopReason: StopReason | null
  /** The changes of the grid for each result, by the position of its statement. */
  edits: Record<number, EditSession>
  isExporting: boolean
  /** A message for the user about a command or an export. */
  notice: string | null
  /** A request to move the cursor of the SQL input to this offset. */
  jumpTo: number | null
  /** The time when the run started, in milliseconds since 1970. `null` if no run is active. */
  runStartedAt: number | null

  connect: (connectionId: string) => Promise<void>
  disconnect: () => Promise<void>
  /**
   * Runs `sql`. Without a session, the run first connects to `connectionId`.
   */
  run: (
    sql: string,
    target: RunTarget,
    connectionId?: string | null,
  ) => Promise<void>
  cancel: () => Promise<void>
  select: (index: number) => void
  fetchMore: () => Promise<void>
  stopFetch: (reason?: StopReason) => Promise<void>
  exportCsv: (index: number) => Promise<void>
  setNotice: (notice: string | null) => void
  setJumpTo: (offset: number | null) => void
  reset: () => void
}

const NO_RESULTS = {
  ranSql: '',
  runState: 'idle' as RunState,
  statements: [] as StatementReport[],
  selected: 0,
  open: null,
  isFetching: false,
  fetchError: null,
  stopReason: null,
  edits: {} as Record<number, EditSession>,
}

const INITIAL = {
  ...NO_RESULTS,
  session: null,
  connectState: { status: 'idle' } as ConnectState,
  isExporting: false,
  notice: null,
  jumpTo: null,
  runStartedAt: null,
}

function connectFailure(detail: string): ConnectState {
  return { status: 'failed', error: { kind: 'other', advice: '', detail } }
}

/** Returns a copy of the statements with more rows in the statement `index`. */
function withMoreRows(
  statements: StatementReport[],
  index: number,
  rows: (string | null)[][],
  isComplete: boolean,
  totalRows: number | null,
  elapsedMs: number,
  messages: string[],
): StatementReport[] {
  return statements.map((statement, i) => {
    if (i !== index || statement.outcome.type !== 'rows') return statement
    const outcome = {
      ...statement.outcome,
      rows: [...statement.outcome.rows, ...rows],
      is_complete: isComplete,
      total_rows: totalRows,
    }
    // The time of the statement is the time of all its fetches.
    const elapsed_ms = statement.elapsed_ms + elapsedMs
    return {
      ...statement,
      elapsed_ms,
      outcome,
      // The messages of the engine come with the end of the result.
      messages: [...statement.messages, ...messages],
    }
  })
}

function loadedRows(statements: StatementReport[], index: number): number {
  const outcome = statements[index]?.outcome
  return outcome?.type === 'rows' ? outcome.rows.length : 0
}

export type QueryStore = StoreApi<QueryState>

/** Makes the query state of one editor tab. Each tab has its own database session. */
export const createQueryStore = (): QueryStore =>
  createStore<QueryState>((set, get) => {
    /** Shows a command error. A session that the backend does not know is closed. */
    const showCommandError = (error: CommandError) => {
      const lost = error.kind === 'no-session'
      set({
        notice: error.message,
        ...(lost ? { session: null, ...NO_RESULTS } : {}),
      })
    }

    /** After a lost connection, the next run connects again. */
    const dropLostSession = (error: QueryError | null | undefined) => {
      const { session } = get()
      if (error?.kind !== 'connection-lost' || !session) return
      set({
        session: null,
        open: null,
        notice:
          'The connection to the server closed. The next run connects again.',
      })
      // The backend session is of no more use. A failure to close it changes nothing.
      commands.sessionClose(session.id).catch(() => {})
    }

    return {
      ...INITIAL,

      connect: async (connectionId) => {
        if (get().connectState.status === 'connecting') return
        await get().disconnect()
        set({ connectState: { status: 'connecting' } })
        try {
          const result = await commands.sessionOpen(connectionId)
          if (result.status === 'error') {
            set({ connectState: connectFailure(result.error.message) })
          } else if (result.data.status === 'failed') {
            set({
              connectState: { status: 'failed', error: result.data.error },
            })
          } else {
            const { id, server } = result.data.session
            set({
              session: { id, connectionId, version: server.version },
              connectState: { status: 'idle' },
            })
            // A connector tells what it can do only when it runs, for example if
            // it gives execution plans. The engine list has this data now.
            void useEngineStore.getState().load()
          }
        } catch (error) {
          set({ connectState: connectFailure(toMessage(error)) })
        }
      },

      disconnect: async () => {
        const { session } = get()
        if (!session) return
        set({ session: null, ...NO_RESULTS })
        try {
          await commands.sessionClose(session.id)
        } catch (error) {
          set({ notice: toMessage(error) })
        }
      },

      run: async (sql, target, connectionId = null) => {
        if (get().runState !== 'idle') return
        // A commit of the grid uses the session, and its answer needs its result.
        if (Object.values(get().edits).some((edit) => edit.isCommitting)) {
          set({ notice: 'Wait until the commit of the grid is complete.' })
          return
        }
        if (!get().session && connectionId) await get().connect(connectionId)
        const { session } = get()
        if (!session) return
        set({
          ...NO_RESULTS,
          ranSql: sql,
          runState: 'running',
          runStartedAt: Date.now(),
          notice: null,
        })
        try {
          const result = await commands.queryRun(session.id, sql, target)
          if (result.status === 'error') {
            set({ runState: 'idle', runStartedAt: null })
            showCommandError(result.error)
            return
          }
          const { statements, open_result } = result.data
          const last = Math.max(statements.length - 1, 0)
          set({
            runState: 'idle',
            runStartedAt: null,
            statements,
            selected: last,
            open:
              open_result === null
                ? null
                : { resultId: open_result, index: last },
            notice:
              statements.length === 0 ? 'There is no statement to run.' : null,
          })
          // A statement without rows can change the schema. The completion then
          // reads the catalog again.
          if (statements.some((s) => s.outcome.type === 'command')) {
            invalidateCatalog(session.connectionId)
          }
          const lastOutcome = statements.at(-1)?.outcome
          dropLostSession(
            lastOutcome?.type === 'failed' ? lastOutcome.error : null,
          )
        } catch (error) {
          set({
            runState: 'idle',
            runStartedAt: null,
            notice: toMessage(error),
          })
        }
      },

      cancel: async () => {
        const { session, runState } = get()
        if (!session || runState !== 'running') return
        set({ runState: 'cancelling' })
        try {
          const result = await commands.queryCancel(session.id)
          if (result.status === 'error') showCommandError(result.error)
        } catch (error) {
          set({ notice: toMessage(error) })
        }
      },

      select: (index) => set({ selected: index }),

      fetchMore: async () => {
        const { session, open, isFetching, statements } = get()
        if (!session || !open || isFetching) return
        if (loadedRows(statements, open.index) >= MAX_LOADED_ROWS) {
          await get().stopFetch('row-limit')
          return
        }
        set({ isFetching: true })
        try {
          const result = await commands.resultFetch(session.id, open.resultId)
          // A new run or a stop can replace the result while the fetch is in progress.
          if (get().open?.resultId !== open.resultId) return
          if (result.status === 'error') {
            set({ open: null })
            showCommandError(result.error)
          } else if (result.data === null) {
            set({ open: null, stopReason: get().stopReason ?? 'user' })
          } else {
            const page = result.data
            set({
              statements: withMoreRows(
                get().statements,
                open.index,
                page.rows,
                page.is_complete,
                page.total_rows,
                page.elapsed_ms,
                page.messages,
              ),
              open: page.is_complete || page.error ? null : open,
              fetchError: page.error,
            })
            dropLostSession(page.error)
          }
        } catch (error) {
          set({ open: null, notice: toMessage(error) })
        } finally {
          set({ isFetching: false })
        }
      },

      stopFetch: async (reason = 'user') => {
        const { session, open } = get()
        if (!session || !open) return
        set({ open: null, stopReason: reason })
        try {
          const result = await commands.resultClose(session.id, open.resultId)
          if (result.status === 'error') showCommandError(result.error)
        } catch (error) {
          set({ notice: toMessage(error) })
        }
      },

      exportCsv: async (index) => {
        const { session, statements, ranSql, isExporting } = get()
        const statement = statements[index]
        if (!session || !statement || isExporting) return
        try {
          const path = await save({
            defaultPath: 'result.csv',
            filters: [{ name: 'CSV', extensions: ['csv'] }],
          })
          if (!path) return
          // The export runs the statement again. The backend closes the open result first.
          set({
            isExporting: true,
            notice: null,
            ...(get().open
              ? { open: null, stopReason: 'export' as const }
              : {}),
          })
          const text = ranSql.slice(statement.range.from, statement.range.to)
          const result = await commands.resultExportCsv(session.id, text, path)
          if (result.status === 'error') {
            showCommandError(result.error)
          } else if (result.data.status === 'failed') {
            set({ notice: `The export failed: ${result.data.error.message}` })
          } else {
            set({
              notice: `Exported ${countText(result.data.rows, 'row')} to ${path}.`,
            })
          }
        } catch (error) {
          set({ notice: toMessage(error) })
        } finally {
          set({ isExporting: false })
        }
      },

      setNotice: (notice) => set({ notice }),
      setJumpTo: (jumpTo) => set({ jumpTo }),
      reset: () => set(INITIAL),
    }
  })

const stores = new Map<string, QueryStore>()

/** Returns the query state of the tab `tabId`. The first call makes it. */
export function getQueryStore(tabId: string): QueryStore {
  let store = stores.get(tabId)
  if (!store) {
    store = createQueryStore()
    stores.set(tabId, store)
  }
  return store
}

/** Closes the database session of a tab and removes its query state. */
export function disposeQueryStore(tabId: string): void {
  const store = stores.get(tabId)
  stores.delete(tabId)
  void store?.getState().disconnect()
}

/** Removes the query state of all tabs. The backend closes the sessions with the workspace. */
export function resetQueryStores(): void {
  stores.clear()
}

const NO_TAB = ''

/** Returns the query state of the active tab. */
export function activeQueryStore(): QueryStore {
  return getQueryStore(sqlTabIdOf(useTabsStore.getState()) ?? NO_TAB)
}

/** Reads the query state of the active tab. */
export function useQuery<T>(selector: (state: QueryState) => T): T {
  const tabId = useTabsStore(sqlTabIdOf) ?? NO_TAB
  return useStore(getQueryStore(tabId), selector)
}

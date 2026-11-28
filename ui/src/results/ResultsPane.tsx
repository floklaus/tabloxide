import { useCallback, useEffect, useState } from 'react'
import { EditBar } from './editing/EditBar'
import { useGridEditing } from './editing/useGridEditing'
import { AiAction } from '../assistant/AiAction'
import type { ActionRequest } from '../assistant/assistantStore'
import { GitConsole } from '../git/GitConsole'
import { ExplainLink } from '../plan/ExplainLink'
import { PlanView } from '../plan/PlanView'
import {
  activeQueryStore,
  MAX_LOADED_ROWS,
  useQuery,
} from '../query/queryStore'
import type { QueryError, StatementReport } from '../query/queryStore'
import type { Location } from '../bindings'
import { sqlTabForTools } from '../tabs/tabsStore'
import { ViewHost } from '../views/ViewHost'
import { AskAboutRows } from './AskAboutRows'
import { useResultsViewStore, type ResultsView } from './resultsViewStore'
import { countText } from '../lib/countText'
import { PanelControls } from '../shell/PanelControls'

const PREVIEW_LENGTH = 48
const numberFormat = new Intl.NumberFormat('en-US')

function elapsed(ms: number): string {
  return ms < 1000 ? `${ms} ms` : `${(ms / 1000).toFixed(2)} s`
}

/** The interval of the timer of an active run. */
const TIMER_INTERVAL_MS = 100

const TIME_COMPLETE =
  'The time from the start of the statement to the end of its result. The application measures it, thus it includes the time of the network.'
const TIME_LOADED =
  'The time to get the rows that are loaded. The application measures it, thus it includes the time of the network. The time increases when more rows load.'

/**
 * The run time of a statement. It is the first item of each status line.
 * `isComplete` is `false` while the result has rows that are not loaded.
 */
function RunTime(props: { ms: number; isComplete?: boolean }) {
  const { ms, isComplete = true } = props
  return (
    <strong
      className="results__time"
      title={isComplete ? TIME_COMPLETE : TIME_LOADED}
    >
      {elapsed(ms)}
    </strong>
  )
}

/** The status of an active run: the time since its start, and the button to stop it. */
function RunStatus() {
  const runState = useQuery((state) => state.runState)
  const startedAt = useQuery((state) => state.runStartedAt)
  const cancel = useQuery((state) => state.cancel)
  const [now, setNow] = useState(() => Date.now())
  useEffect(() => {
    if (startedAt === null) return
    const timer = window.setInterval(
      () => setNow(Date.now()),
      TIMER_INTERVAL_MS,
    )
    return () => window.clearInterval(timer)
  }, [startedAt])
  if (runState === 'idle') return null
  const seconds =
    startedAt === null ? null : Math.max(0, now - startedAt) / 1000
  return (
    <div className="results__bar">
      {/* Not a live region: a screen reader must not read each change of the time. */}
      <p className="results__status">
        {runState === 'running' ? 'Running…' : 'Cancelling…'}
        {seconds !== null && (
          <>
            {' '}
            <strong className="results__time">{seconds.toFixed(1)} s</strong>
          </>
        )}
      </p>
      <button
        type="button"
        className="button button--small button--danger-outline"
        disabled={runState !== 'running'}
        title="Stop the statement (Ctrl+.)"
        onClick={() => void cancel()}
      >
        Cancel
      </button>
    </div>
  )
}

function summary(statement: StatementReport): string {
  const { outcome } = statement
  if (outcome.type === 'failed') {
    return outcome.error.kind === 'cancelled' ? 'Cancelled' : 'Failed'
  }
  if (outcome.type === 'command') return countText(outcome.affected_rows, 'row')
  return countText(outcome.total_rows ?? outcome.rows.length, 'row')
}

function preview(sql: string, statement: StatementReport): string {
  const text = sql
    .slice(statement.range.from, statement.range.to)
    .replace(/\s+/g, ' ')
  return text.length > PREVIEW_LENGTH
    ? `${text.slice(0, PREVIEW_LENGTH)}…`
    : text
}

const ERROR_TITLES: Record<QueryError['kind'], string> = {
  database: 'The statement failed',
  cancelled: 'The statement was cancelled',
  timeout: 'The statement exceeded the query timeout',
  'connection-lost': 'The connection closed',
  other: 'The statement failed',
}

/** The errors that the AI can explain. A cancel or a lost connection is not one. */
const FIXABLE: ReadonlySet<QueryError['kind']> = new Set(['database', 'other'])

/** Makes the request of "Explain and fix" for the statement that failed. */
function fixRequest(
  error: QueryError,
  range: StatementReport['range'],
): ActionRequest {
  const sql = activeQueryStore().getState().ranSql
  const original = sql.slice(range.from, range.to)
  const tab = sqlTabForTools()
  return {
    task: 'query-error',
    text: 'Explain the error and fix the statement.',
    context: {
      type: 'query-error',
      statement: original,
      message: error.message,
      detail: error.detail,
      position: error.position,
      hint: error.hint,
      code: error.code,
    },
    ...(tab
      ? {
          replace: {
            tabId: tab.id,
            tabTitle: tab.title,
            from: range.from,
            to: range.to,
            document: sql,
          },
        }
      : {}),
  }
}

function ErrorMessage(props: {
  error: QueryError
  location: Location | null
  /** The statement that failed. Without it, the AI action is not available. */
  range?: StatementReport['range']
}) {
  const { error, location, range } = props
  const setJumpTo = useQuery((state) => state.setJumpTo)
  const canFix = range !== undefined && FIXABLE.has(error.kind)
  return (
    <div className="message message--error" role="alert">
      <p className="message__title">{ERROR_TITLES[error.kind]}</p>
      <p className="message__detail">{error.message}</p>
      {error.detail && <p className="message__detail">{error.detail}</p>}
      {error.hint && <p className="message__detail">Hint: {error.hint}</p>}
      {error.code && (
        <p className="message__detail">Error code: {error.code}</p>
      )}
      {(location || canFix) && (
        <div className="message__actions">
          {canFix && (
            <AiAction
              label="Explain and fix"
              title="The AI explains the error and proposes a fix. The request sends the statement, the error, and the structure of the database. It sends no rows."
              request={() => fixRequest(error, range)}
            />
          )}
          {location && (
            <button
              type="button"
              className="link-button"
              onClick={() => setJumpTo(location.offset)}
            >
              Go to line {location.line}, column {location.column}
            </button>
          )}
        </div>
      )}
    </div>
  )
}

function RowsStatus(props: { statement: StatementReport; index: number }) {
  const { statement, index } = props
  const open = useQuery((state) => state.open)
  const isFetching = useQuery((state) => state.isFetching)
  const stopReason = useQuery((state) => state.stopReason)
  const { outcome } = statement
  if (outcome.type !== 'rows') return null

  const loaded = outcome.rows.length
  const total = outcome.total_rows
  const isOpen = open?.index === index
  let text = countText(loaded, 'row')
  if (isOpen) {
    text += isFetching ? ' loaded. Loading more…' : ' loaded. Scroll for more.'
  } else if (!outcome.is_complete && stopReason === 'row-limit') {
    text += ` loaded. The row limit of ${numberFormat.format(MAX_LOADED_ROWS)} stopped the fetch.`
  } else if (!outcome.is_complete && stopReason === 'export') {
    text += ' loaded. The export closed this result.'
  } else if (!outcome.is_complete && stopReason === 'assistant') {
    text += ' loaded. The assistant used the session and closed this result.'
  } else if (!outcome.is_complete && stopReason === 'plan') {
    text += ' loaded. The plan read used the session and closed this result.'
  } else if (!outcome.is_complete && stopReason === 'edit') {
    text +=
      ' loaded. The changes of the grid used the session and closed this result.'
  } else if (!outcome.is_complete) {
    text += ' loaded. The fetch stopped before the end.'
  } else if (total !== null && total > loaded) {
    text = `The first ${numberFormat.format(loaded)} of ${countText(total, 'row')}. To see all rows, run a statement that only reads data as the last statement.`
  }
  return (
    <span className="results__status" role="status">
      <RunTime ms={statement.elapsed_ms} isComplete={outcome.is_complete} />
      {isOpen ? ' so far · ' : ' · '}
      {text}
    </span>
  )
}

/**
 * The messages of the engine about a statement, for example the notices and the
 * warnings of PostgreSQL. They are not errors.
 */
function Messages({ messages }: { messages: string[] }) {
  if (messages.length === 0) return null
  return (
    <ul className="results__messages" aria-label="Messages of the database">
      {messages.map((message, index) => (
        <li key={index}>{message}</li>
      ))}
    </ul>
  )
}

/** The text of the statement of a result, without the other statements of the run. */
function statementText(sql: string, statement: StatementReport): string {
  return sql.slice(statement.range.from, statement.range.to)
}

function StatementView(props: { statement: StatementReport; index: number }) {
  const { statement, index } = props
  const ranSql = useQuery((state) => state.ranSql)
  const editing = useGridEditing(index)
  const explainLink = (
    <ExplainLink
      statement={statementText(ranSql, statement)}
      elapsedMs={statement.elapsed_ms}
    />
  )
  const open = useQuery((state) => state.open)
  const fetchError = useQuery((state) => state.fetchError)
  const isExporting = useQuery((state) => state.isExporting)
  const fetchMore = useQuery((state) => state.fetchMore)
  const stopFetch = useQuery((state) => state.stopFetch)
  const exportCsv = useQuery((state) => state.exportCsv)
  // A view asks for rows in an effect. The function must stay the same.
  const needMore = useCallback(() => void fetchMore(), [fetchMore])
  const { outcome } = statement

  if (outcome.type === 'failed') {
    return (
      <>
        <p className="results__status" role="status">
          {outcome.error.kind === 'cancelled' ? 'Cancelled' : 'Failed'} after{' '}
          <RunTime ms={statement.elapsed_ms} />.
        </p>
        <ErrorMessage
          error={outcome.error}
          location={outcome.location}
          range={statement.range}
        />
      </>
    )
  }
  if (outcome.type === 'command') {
    return (
      <div className="results__bar">
        <p className="results__status" role="status">
          <RunTime ms={statement.elapsed_ms} /> · The statement is complete.{' '}
          {countText(outcome.affected_rows, 'row')} affected.
        </p>
        {explainLink}
        <Messages messages={statement.messages} />
      </div>
    )
  }
  const isOpen = open?.index === index
  return (
    <>
      {fetchError && isLast(index) && (
        <ErrorMessage error={fetchError} location={null} />
      )}
      <EditBar index={index} />
      <ViewHost
        statementFrom={statement.range.from}
        runIndex={index}
        editing={editing}
        columns={outcome.columns}
        rows={outcome.rows}
        hasMore={isOpen}
        onNeedMore={needMore}
        isComplete={outcome.is_complete}
        totalRows={outcome.total_rows}
      />
      <Messages messages={statement.messages} />
      <div className="results__bar results__bar--footer">
        <RowsStatus statement={statement} index={index} />
        {explainLink}
        <span className="title-bar__spacer" />
        {isOpen && (
          <button
            type="button"
            className="button button--small"
            onClick={() => void stopFetch()}
          >
            Stop fetch
          </button>
        )}
        <AskAboutRows
          columns={outcome.columns}
          rows={outcome.rows}
          totalRows={outcome.total_rows}
        />
        <button
          type="button"
          className="button button--small"
          disabled={isExporting}
          title="The export runs the statement again and writes all rows to a file."
          onClick={() => void exportCsv(index)}
        >
          {isExporting ? 'Exporting…' : 'Export CSV'}
        </button>
      </div>
    </>
  )
}

/** Only the last statement of a run can have an open result and thus a fetch error. */
function isLast(index: number): boolean {
  return index === activeQueryStore().getState().statements.length - 1
}

function Results() {
  const hasConnection = useQuery((state) => state.session !== null)
  const runState = useQuery((state) => state.runState)
  const statements = useQuery((state) => state.statements)
  const selected = useQuery((state) => state.selected)
  const ranSql = useQuery((state) => state.ranSql)
  const notice = useQuery((state) => state.notice)
  const select = useQuery((state) => state.select)
  const setNotice = useQuery((state) => state.setNotice)
  const statement = statements[selected]

  return (
    <>
      {notice && (
        <div className="banner" role="status">
          <span>{notice}</span>
          <button
            type="button"
            className="link-button"
            onClick={() => setNotice(null)}
          >
            Dismiss
          </button>
        </div>
      )}
      <RunStatus />
      {runState === 'idle' && !statement && (
        <p className="pane__hint">
          {hasConnection
            ? 'Run a statement to see its result here.'
            : 'Select a connection, then run a statement.'}
        </p>
      )}
      {statements.length > 1 && (
        <ol className="results__statements" aria-label="Statements of the run">
          {statements.map((item, index) => (
            <li key={index}>
              <button
                type="button"
                className="results__statement"
                aria-current={index === selected}
                onClick={() => select(index)}
              >
                <span className="results__sql">{preview(ranSql, item)}</span>
                <span>{summary(item)}</span>
                <span>{elapsed(item.elapsed_ms)}</span>
              </button>
            </li>
          ))}
        </ol>
      )}
      {statement && <StatementView statement={statement} index={selected} />}
    </>
  )
}

export function ResultsPane() {
  const view = useResultsViewStore((state) => state.view)
  const setView = useResultsViewStore((state) => state.setView)
  // A run shows the Results view. Without this, the status and the time of a
  // statement stay hidden behind the Plan view or the Git console.
  const runStartedAt = useQuery((state) => state.runStartedAt)
  useEffect(() => {
    if (runStartedAt !== null) setView('results')
  }, [runStartedAt, setView])
  const views: { id: ResultsView; label: string }[] = [
    { id: 'results', label: 'Results' },
    { id: 'plan', label: 'Plan' },
    { id: 'console', label: 'Git console' },
  ]

  return (
    <section className="pane results" aria-label="Results" data-area="results">
      <div className="results__head">
        <div
          className="results__views"
          role="tablist"
          aria-label="Results views"
        >
          {views.map((item) => (
            <button
              key={item.id}
              type="button"
              role="tab"
              className="results__view"
              aria-selected={view === item.id}
              onClick={() => setView(item.id)}
            >
              {item.label}
            </button>
          ))}
        </div>
        <PanelControls panel="results" />
      </div>
      <div className="results__content">
        {view === 'results' && <Results />}
        {view === 'plan' && <PlanView />}
        {view === 'console' && <GitConsole />}
      </div>
    </section>
  )
}

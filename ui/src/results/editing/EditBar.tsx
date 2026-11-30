import { useState } from 'react'
import { Modal } from '../../connections/Modal'
import { toMessage } from '../../lib/errors'
import { usePreferencesStore } from '../../preferences/preferencesStore'
import { activeQueryStore, useQuery } from '../../query/queryStore'
import { useWorkspaceStore } from '../../workspace/workspaceStore'
import {
  commitEdits,
  discardEdits,
  editSessionOf,
  editStatements,
} from './editActions'
import { editCounts, hasEdits } from './editModel'

function countPart(count: number, adjective: string): string | null {
  if (count === 0) return null
  return count === 1 ? `1 ${adjective} row` : `${count} ${adjective} rows`
}

/** For example "1 changed row, 2 deleted rows, and 1 new row". */
function countWords(counts: ReturnType<typeof editCounts>): string {
  const parts = [
    countPart(counts.changedRows, 'changed'),
    countPart(counts.deletedRows, 'deleted'),
    countPart(counts.newRows, 'new'),
  ].filter((part): part is string => part !== null)
  if (parts.length <= 2) return parts.join(' and ')
  return `${parts.slice(0, -1).join(', ')}, and ${parts.at(-1)}`
}

/** The connection of the active tab, for the confirmation rule of its environment. */
function useConnection() {
  const connectionId = useQuery((state) => state.session?.connectionId)
  return useWorkspaceStore((state) =>
    state.workspace?.connections.find((item) => item.id === connectionId),
  )
}

type Review = { statements: string[]; isConfirm: boolean }

/** The statements of a commit. With `isConfirm`, the dialog also commits. */
function ReviewDialog(props: {
  review: Review
  connectionName: string
  isProduction: boolean
  onCommit: () => void
  onClose: () => void
}) {
  const { review, connectionName, isProduction, onCommit, onClose } = props
  return (
    <Modal
      title={
        review.isConfirm ? 'Commit the changes?' : 'Statements of the commit'
      }
      onClose={onClose}
      isWide
    >
      {review.isConfirm && (
        <p className={isProduction ? 'message message--error' : 'message'}>
          The changes go to <strong>{connectionName}</strong> in one
          transaction.
        </p>
      )}
      <pre className="edit-review__sql">{review.statements.join(';\n')};</pre>
      <div className="modal__actions">
        <button type="button" className="button" onClick={onClose}>
          {review.isConfirm ? 'Cancel' : 'Close'}
        </button>
        {review.isConfirm && (
          <button
            type="button"
            className="button button--danger"
            onClick={onCommit}
          >
            Commit
          </button>
        )}
      </div>
    </Modal>
  )
}

/**
 * The state of the changes of a result in the grid: the changes that are not
 * committed, with Commit and Discard, the cause of a failed commit, or the cause
 * that the rows cannot change.
 */
export function EditBar({ index }: { index: number }) {
  const session = useQuery((state) => editSessionOf(state, index))
  const connection = useConnection()
  const guardrails = usePreferencesStore(
    (state) => state.preferences.guardrails,
  )
  const [review, setReview] = useState<Review | null>(null)
  const [reviewError, setReviewError] = useState<string | null>(null)
  const counts = editCounts(session.pending)
  const { deletedRows } = counts
  const hasChanges = hasEdits(session.pending)
  const store = activeQueryStore()

  const openReview = async (isConfirm: boolean) => {
    try {
      setReviewError(null)
      setReview({ statements: await editStatements(store, index), isConfirm })
    } catch (error) {
      setReviewError(toMessage(error))
    }
  }
  const commit = () => {
    const rule = connection ? guardrails[connection.environment] : 'always'
    const needsConfirm =
      rule === 'always' || (rule === 'risky' && deletedRows > 0)
    if (needsConfirm) void openReview(true)
    else void commitEdits(store, index)
  }

  const check = session.check
  const refusal =
    session.isRefused &&
    check !== null &&
    check !== 'checking' &&
    check.type === 'read-only'
      ? check.reason
      : null
  const error = session.error ?? reviewError

  if (!hasChanges && !error && !session.done && !refusal) return null
  return (
    <div className="edit-bar">
      {refusal && (
        <p className="message" role="status">
          The rows of this result cannot change. {refusal}
        </p>
      )}
      {error && (
        <p className="message message--error" role="alert">
          The commit failed. No change is committed. {error}
          {session.errorRow !== null &&
            ' The red mark at the row number shows the row.'}
        </p>
      )}
      {session.done && !hasChanges && (
        <p className="results__status" role="status">
          {session.done}
        </p>
      )}
      {hasChanges && (
        <div className="edit-bar__changes">
          <span role="status">{countWords(counts)}. Not committed.</span>
          <span className="title-bar__spacer" />
          <button
            type="button"
            className="link-button"
            onClick={() => void openReview(false)}
          >
            Show SQL
          </button>
          <button
            type="button"
            className="button button--small"
            disabled={session.isCommitting}
            onClick={() => discardEdits(store, index)}
          >
            Discard
          </button>
          <button
            type="button"
            className="button button--small button--primary"
            disabled={session.isCommitting}
            onClick={commit}
          >
            {session.isCommitting ? 'Committing…' : 'Commit'}
          </button>
        </div>
      )}
      {review && (
        <ReviewDialog
          review={review}
          connectionName={connection?.name ?? 'the database'}
          isProduction={connection?.environment === 'production'}
          onClose={() => setReview(null)}
          onCommit={() => {
            setReview(null)
            void commitEdits(store, index)
          }}
        />
      )}
    </div>
  )
}

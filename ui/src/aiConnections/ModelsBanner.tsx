import type { ModelList } from './aiTypes'
import { relativeTime } from '../lib/relativeTime'
import { Icon } from '../shell/icons'
import type { ModelsState } from './aiConnectionStore'
import { countText } from './modelFormat'

type Props = {
  state: ModelsState | undefined
  /** Gets the list from the service again. Without it, the banner has no button. */
  onRefresh?: () => void
  /** A sentence after "Connected.", for a key that is not stored yet. */
  readyText?: (list: ModelList) => string
}

/**
 * Tells if the service accepted the key of a connection, and how old the list of
 * models is. A failure shows the message of the service.
 */
export function ModelsBanner({ state, onRefresh, readyText }: Props) {
  if (state === undefined) return null
  if (state.status === 'loading') {
    return (
      <p className="ai-banner" role="status">
        Getting the list of models from the service…
      </p>
    )
  }
  const refresh = onRefresh && (
    <button type="button" className="button button--small" onClick={onRefresh}>
      <Icon name="refresh" size={14} />
      Get the list again
    </button>
  )
  if (state.status === 'error' || state.status === 'failed') {
    const message =
      state.status === 'error' ? state.message : state.error.message
    const cached = state.status === 'failed' ? state.cached : null
    return (
      <div className="ai-banner ai-banner--error" role="alert">
        <p>
          {message}
          {cached &&
            ` The list below is from ${relativeTime(cached.fetched_at_secs)}.`}
        </p>
        {refresh}
      </div>
    )
  }
  const { list } = state
  const newCount = list.new_ids.length
  return (
    <div className="ai-banner ai-banner--ok" role="status">
      <Icon name="check" size={16} />
      <p>
        Connected.{' '}
        {readyText
          ? readyText(list)
          : `The service sent the list of models ${relativeTime(list.fetched_at_secs)}.`}
        {!readyText && newCount > 0 && (
          <>
            {' '}
            <strong>
              {countText(newCount, 'model is new', 'models are new')}
            </strong>{' '}
            since the last list.
          </>
        )}
      </p>
      {refresh}
    </div>
  )
}

import { useEffect, useId, useState, type FormEvent } from 'react'
import type { AiConnectionView } from './aiTypes'
import {
  listOf,
  useAiConnectionStore,
  type ModelsState,
} from './aiConnectionStore'
import { ModelsBanner } from './ModelsBanner'
import { ModelTable } from './ModelTable'

type Props = {
  view: AiConnectionView
  /** Closes the dialog, after a save or without one. */
  onClose: () => void
}

/** The values that the user changed. A value without a change comes from the store. */
type Edits = {
  name?: string
  shown?: string[]
  defaultModel?: string | null
  showsNew?: boolean
  isDefault?: boolean
}

/**
 * The settings of one AI connection: its name, its API key, and the models that
 * the assistant shows. The form never shows the stored key. A new key replaces
 * it.
 */
export function AiConnectionDetail({ view, onClose }: Props) {
  const { connection } = view
  const nameId = useId()
  const keyId = useId()
  const keyHintId = useId()
  const models = useAiConnectionStore((state) => state.models[connection.id])
  const error = useAiConnectionStore((state) => state.error)
  const { loadModels, save, remove, test } = useAiConnectionStore.getState()
  const [edits, setEdits] = useState<Edits>({})
  const [apiKey, setApiKey] = useState('')
  /** The result of the test of a key that is not stored yet. */
  const [keyTest, setKeyTest] = useState<ModelsState | undefined>(undefined)
  const [isRemoving, setIsRemoving] = useState(false)
  const [isSaving, setIsSaving] = useState(false)

  useEffect(() => {
    // The stored list is not older than one day. The store asks the service if it is.
    const { models, loadModels } = useAiConnectionStore.getState()
    if (view.has_key && models[connection.id] === undefined) {
      void loadModels(connection.id, false)
    }
  }, [connection.id, view.has_key])

  const name = edits.name ?? connection.name
  const shown = edits.shown ?? connection.shown_models
  const defaultModel =
    edits.defaultModel === undefined
      ? connection.default_model
      : edits.defaultModel
  const showsNew = edits.showsNew ?? connection.show_new_models
  const isDefault = edits.isDefault ?? view.is_default
  const list = listOf(models)
  const newKey = apiKey.trim()

  const runTest = async () => {
    if (newKey === '') {
      setKeyTest(undefined)
      void loadModels(connection.id, true)
      return
    }
    setKeyTest({ status: 'loading' })
    setKeyTest(await test(newKey))
  }

  const submit = async (event: FormEvent) => {
    event.preventDefault()
    setIsSaving(true)
    const id = await save(
      {
        ...connection,
        name,
        shown_models: shown,
        default_model: defaultModel,
        show_new_models: showsNew,
      },
      newKey === '' ? null : newKey,
      isDefault && !view.is_default,
    )
    setIsSaving(false)
    if (id === null) return
    // A different key can have different models.
    if (newKey !== '') void loadModels(id, true)
    onClose()
  }

  return (
    <form
      className="ai-detail"
      aria-label={`Connection ${connection.name}`}
      onSubmit={(event) => void submit(event)}
    >
      <div className="ai-detail__top">
        <div className="field">
          <label className="field__label" htmlFor={nameId}>
            Name
          </label>
          <input
            id={nameId}
            type="text"
            required
            maxLength={60}
            value={name}
            onChange={(event) =>
              setEdits({ ...edits, name: event.target.value })
            }
          />
        </div>
        <div className="field ai-detail__key">
          <label className="field__label" htmlFor={keyId}>
            API key of Anthropic
          </label>
          <input
            id={keyId}
            type="password"
            autoComplete="off"
            spellCheck={false}
            aria-describedby={keyHintId}
            placeholder={view.has_key ? '••••••••••••••••' : ''}
            value={apiKey}
            onChange={(event) => {
              setApiKey(event.target.value)
              setKeyTest(undefined)
            }}
          />
          <p id={keyHintId} className="field__hint">
            {view.has_key
              ? 'A key is stored in the credential store of the operating system. Enter a new key to replace it.'
              : 'No key is stored. Enter the API key of the connection.'}
          </p>
        </div>
        <button
          type="button"
          className="button"
          disabled={newKey === '' && !view.has_key}
          onClick={() => void runTest()}
        >
          Test the connection
        </button>
        <button
          type="button"
          className="link-button link-button--danger"
          onClick={() => setIsRemoving(true)}
        >
          Remove
        </button>
      </div>

      {isRemoving && (
        <div
          className="ai-banner ai-banner--error"
          role="alertdialog"
          aria-label="Remove the connection"
        >
          <p>
            Remove the connection “{connection.name}”? This also removes its
            stored API key.
          </p>
          <button
            type="button"
            className="button button--small"
            onClick={() => setIsRemoving(false)}
          >
            Keep
          </button>
          <button
            type="button"
            className="button button--small button--danger"
            onClick={() => void remove(connection.id)}
          >
            Remove the connection
          </button>
        </div>
      )}

      {keyTest !== undefined ? (
        <ModelsBanner
          state={keyTest}
          readyText={(tested) =>
            `The service accepts the new key. It has ${tested.models.length} models. Select Save to store the key.`
          }
        />
      ) : (
        <ModelsBanner
          state={models}
          onRefresh={
            view.has_key
              ? () => void loadModels(connection.id, true)
              : undefined
          }
        />
      )}

      <label className="ai-detail__check">
        <input
          type="checkbox"
          checked={isDefault}
          // A different connection becomes the default when the user selects it there.
          disabled={view.is_default}
          onChange={(event) =>
            setEdits({ ...edits, isDefault: event.target.checked })
          }
        />
        Use this connection for a new conversation
      </label>

      {list && (
        <>
          <div className="ai-detail__models-head">
            <h3>Models</h3>
            <p>
              Select the models that the assistant shows. Select one default
              model.
            </p>
            <label className="ai-detail__check">
              <input
                type="checkbox"
                checked={showsNew}
                onChange={(event) =>
                  setEdits({ ...edits, showsNew: event.target.checked })
                }
              />
              Show new models automatically
            </label>
          </div>
          <ModelTable
            list={list}
            shown={shown}
            defaultModel={defaultModel}
            onChange={(nextShown, nextDefault) =>
              setEdits({
                ...edits,
                shown: nextShown,
                defaultModel: nextDefault,
              })
            }
          />
          <p className="field__hint">
            The service gives the names, the sizes, and the features. The prices
            come from a list in the application. If a model is not in that list,
            the price shows “Unknown”.
          </p>
        </>
      )}

      {error && (
        <p className="ai-banner ai-banner--error" role="alert">
          {error}
        </p>
      )}
      <div className="modal__actions">
        <button type="button" className="button" onClick={onClose}>
          Cancel
        </button>
        <button
          type="submit"
          className="button button--primary"
          disabled={isSaving}
        >
          Save
        </button>
      </div>
    </form>
  )
}

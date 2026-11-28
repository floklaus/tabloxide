import { useId, useState, type FormEvent } from 'react'
import { useAiConnectionStore, type ModelsState } from './aiConnectionStore'
import { ModelsBanner } from './ModelsBanner'

/** The number of models that a new connection shows. The backend has the same number. */
const FIRST_SHOWN_MODELS = 4

/** The AI services of the form. Only the first one is built. */
const PROVIDERS = [
  {
    id: 'anthropic',
    name: 'Anthropic (Claude)',
    detail: 'Claude API with an API key',
    isPlanned: false,
  },
  { id: 'openai', name: 'OpenAI', detail: 'API key', isPlanned: true },
  { id: 'gemini', name: 'Google Gemini', detail: 'API key', isPlanned: true },
  {
    id: 'ollama',
    name: 'Ollama',
    detail: 'Models on this computer, no key',
    isPlanned: true,
  },
  {
    id: 'openai-compatible',
    name: 'OpenAI-compatible service',
    detail: 'An address and a key, for example OpenRouter or LM Studio',
    isPlanned: true,
  },
]

type Props = {
  /** `id` is the new connection. `null` if the user added none. */
  onDone: (id: string | null) => void
}

/** The form for a new AI connection: the service, a name, and the API key. */
export function AddAiConnection({ onDone }: Props) {
  const nameId = useId()
  const keyId = useId()
  const keyHintId = useId()
  const error = useAiConnectionStore((state) => state.error)
  const { save, loadModels, test } = useAiConnectionStore.getState()
  const [name, setName] = useState('Claude')
  const [apiKey, setApiKey] = useState('')
  const [keyTest, setKeyTest] = useState<ModelsState | undefined>(undefined)
  const [isSaving, setIsSaving] = useState(false)
  const key = apiKey.trim()

  const runTest = async () => {
    setKeyTest({ status: 'loading' })
    setKeyTest(await test(key))
  }

  const submit = async (event: FormEvent) => {
    event.preventDefault()
    setIsSaving(true)
    const id = await save(
      {
        id: '',
        name,
        provider: 'anthropic',
        shown_models: [],
        default_model: null,
        show_new_models: true,
      },
      key,
      false,
    )
    // The first list of models sets the shown models and the default model.
    if (id !== null) await loadModels(id, true)
    setIsSaving(false)
    if (id !== null) onDone(id)
  }

  return (
    <form
      className="ai-detail"
      aria-label="Add an AI connection"
      onSubmit={(event) => void submit(event)}
    >
      <h3 className="ai-detail__title">Add an AI connection</h3>
      <fieldset className="ai-providers">
        <legend className="field__label">Provider</legend>
        {PROVIDERS.map((provider) => (
          <label
            key={provider.id}
            className={`ai-provider ${provider.isPlanned ? 'is-planned' : 'is-selected'}`}
          >
            <input
              type="radio"
              name="ai-provider"
              value={provider.id}
              checked={!provider.isPlanned}
              disabled={provider.isPlanned}
              readOnly
            />
            <span className="ai-provider__text">
              <span className="ai-provider__name">{provider.name}</span>
              <span className="ai-provider__detail">{provider.detail}</span>
            </span>
            {provider.isPlanned && (
              <span className="ai-provider__planned">Planned</span>
            )}
          </label>
        ))}
      </fieldset>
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
            onChange={(event) => setName(event.target.value)}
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
            required
            aria-describedby={keyHintId}
            value={apiKey}
            onChange={(event) => {
              setApiKey(event.target.value)
              setKeyTest(undefined)
            }}
          />
          <p id={keyHintId} className="field__hint">
            Make a key in the Claude Console. The application keeps the key in
            the credential store of the operating system.
          </p>
        </div>
      </div>
      <ModelsBanner
        state={keyTest}
        readyText={(list) =>
          `The service has ${list.models.length} models. The application shows the ${Math.min(FIRST_SHOWN_MODELS, list.models.length)} newest models.`
        }
      />
      <p className="field__hint">
        The application gets the list of models from the service when you add
        the connection, when you open this dialog, and one time each day.
      </p>
      {error && (
        <p className="ai-banner ai-banner--error" role="alert">
          {error}
        </p>
      )}
      <div className="modal__actions">
        <button type="button" className="button" onClick={() => onDone(null)}>
          Cancel
        </button>
        <button
          type="button"
          className="button"
          disabled={key === ''}
          onClick={() => void runTest()}
        >
          Test the connection
        </button>
        <button
          type="submit"
          className="button button--primary"
          disabled={isSaving}
        >
          Add the connection
        </button>
      </div>
    </form>
  )
}

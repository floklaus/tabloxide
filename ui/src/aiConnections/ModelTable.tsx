import { useState } from 'react'
import type { ModelInfo, ModelList } from './aiTypes'
import { countText, featuresText, priceText, tokensText } from './modelFormat'

/** The table shows this number of the newest models before the user asks for more. */
const FIRST_ROWS = 6

type Props = {
  list: ModelList
  /** The identifiers of the models that the assistant shows. */
  shown: string[]
  /** The model of a new conversation. */
  defaultModel: string | null
  onChange: (shown: string[], defaultModel: string | null) => void
}

/**
 * The models of a connection. The user selects the models that the assistant
 * shows, and one default model. The default model always shows.
 */
export function ModelTable({ list, shown, defaultModel, onChange }: Props) {
  const [showsAll, setShowsAll] = useState(false)
  // A model that the assistant shows is always in the table, also an older one.
  const isFirst = (model: ModelInfo, index: number) =>
    index < FIRST_ROWS || shown.includes(model.id) || model.id === defaultModel
  const rows = showsAll ? list.models : list.models.filter(isFirst)
  const hidden = list.models.length - rows.length

  const setShown = (id: string, isShown: boolean) =>
    onChange(
      isShown ? [...shown, id] : shown.filter((item) => item !== id),
      defaultModel,
    )
  const setDefault = (id: string) =>
    onChange(shown.includes(id) ? shown : [...shown, id], id)

  return (
    <div className="ai-models">
      <table className="ai-models__table">
        <thead>
          <tr>
            <th scope="col">Show</th>
            <th scope="col">Model</th>
            <th scope="col">Context</th>
            <th scope="col">Output</th>
            <th scope="col">Features</th>
            <th scope="col" className="ai-models__price">
              Price per 1M tokens (in / out)
            </th>
            <th scope="col">Default</th>
          </tr>
        </thead>
        <tbody>
          {rows.map((model) => {
            const isDefault = model.id === defaultModel
            return (
              <tr key={model.id} className={isDefault ? 'is-default' : ''}>
                <td>
                  <input
                    type="checkbox"
                    aria-label={`Show ${model.display_name}`}
                    checked={shown.includes(model.id)}
                    // The default model always shows.
                    disabled={isDefault}
                    title={
                      isDefault ? 'The default model always shows.' : undefined
                    }
                    onChange={(event) =>
                      setShown(model.id, event.target.checked)
                    }
                  />
                </td>
                <th scope="row">
                  <span className="ai-models__name">
                    {model.display_name}
                    {list.new_ids.includes(model.id) && (
                      <span className="ai-models__new">New</span>
                    )}
                  </span>
                  <code className="ai-models__id">{model.id}</code>
                </th>
                <td>{tokensText(model.context_tokens)}</td>
                <td>{tokensText(model.max_output_tokens)}</td>
                <td>{featuresText(model.features)}</td>
                <td className="ai-models__price">{priceText(model.id)}</td>
                <td>
                  <input
                    type="radio"
                    name="ai-default-model"
                    aria-label={`Default model: ${model.display_name}`}
                    checked={isDefault}
                    onChange={() => setDefault(model.id)}
                  />
                </td>
              </tr>
            )
          })}
        </tbody>
      </table>
      {hidden > 0 && (
        <button
          type="button"
          className="link-button ai-models__more"
          onClick={() => setShowsAll(true)}
        >
          Show {countText(hidden, 'older model', 'older models')}
        </button>
      )}
    </div>
  )
}

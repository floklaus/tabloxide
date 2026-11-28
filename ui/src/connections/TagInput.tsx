import { useId, useState, type KeyboardEvent } from 'react'
import { addTags } from './formModel'

type Props = {
  id?: string
  tags: string[]
  /** The tags of the other connections, as suggestions. */
  suggestions: string[]
  onChange: (tags: string[]) => void
  'aria-describedby'?: string
  'aria-invalid'?: boolean
}

/**
 * The tags of a connection: each tag with a button that removes it, and a field
 * for a new tag. Enter or a comma adds the text as a tag. Backspace in the empty
 * field removes the last tag.
 */
export function TagInput(props: Props) {
  const { tags, suggestions, onChange } = props
  const [text, setText] = useState('')
  const listId = useId()
  const add = (value: string) => {
    if (value.trim() === '') return
    onChange(addTags(tags, value))
    setText('')
  }
  const onKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === 'Enter' || event.key === ',') {
      event.preventDefault()
      add(text)
    } else if (event.key === 'Backspace' && text === '' && tags.length > 0) {
      onChange(tags.slice(0, -1))
    }
  }
  const unused = suggestions.filter(
    (tag) => !tags.some((item) => item.toLowerCase() === tag.toLowerCase()),
  )
  return (
    <div className="tag-input">
      {tags.map((tag) => (
        <span key={tag} className="tag">
          {tag}
          <button
            type="button"
            className="tag__remove"
            aria-label={`Remove the tag ${tag}`}
            title={`Remove the tag ${tag}`}
            onClick={() => onChange(tags.filter((item) => item !== tag))}
          >
            ×
          </button>
        </span>
      ))}
      <input
        id={props.id}
        type="text"
        role="combobox"
        aria-expanded={false}
        aria-describedby={props['aria-describedby']}
        aria-invalid={props['aria-invalid']}
        list={listId}
        className="tag-input__field"
        placeholder={tags.length === 0 ? 'Add a tag' : ''}
        autoComplete="off"
        value={text}
        onChange={(event) => {
          // A pasted text with commas gives more than one tag.
          const value = event.target.value
          if (value.includes(',')) add(value)
          else setText(value)
        }}
        onKeyDown={onKeyDown}
        onBlur={() => add(text)}
      />
      <datalist id={listId}>
        {unused.map((tag) => (
          <option key={tag} value={tag} />
        ))}
      </datalist>
    </div>
  )
}

import { useRef, useState, type KeyboardEvent } from 'react'

/** Where the selection goes after the editor closes. */
export type EditMove = 'none' | 'next' | 'previous'

type Props = {
  initial: string
  column: string
  isRight: boolean
  /** `text` is `undefined` if the user cancelled the change. */
  onDone: (text: string | undefined, move: EditMove) => void
}

/**
 * The editor of one cell. Enter keeps the new value, Shift+Enter adds a line,
 * Esc cancels, and Tab keeps the value and goes to the next cell.
 */
export function CellEditor({ initial, column, isRight, onDone }: Props) {
  const [text, setText] = useState(initial)
  const isDone = useRef(false)
  const finish = (value: string | undefined, move: EditMove) => {
    if (isDone.current) return
    isDone.current = true
    // An unchanged text is no change. Thus a NULL cell does not become an empty text.
    onDone(value === initial ? undefined : value, move)
  }
  const onKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    // The keys of the grid must not move the selection while the editor is open.
    event.stopPropagation()
    if (event.key === 'Escape') {
      event.preventDefault()
      finish(undefined, 'none')
    } else if (event.key === 'Enter' && !event.shiftKey) {
      event.preventDefault()
      finish(text, 'none')
    } else if (event.key === 'Tab') {
      event.preventDefault()
      finish(text, event.shiftKey ? 'previous' : 'next')
    }
  }
  return (
    <textarea
      className={`grid__editor${isRight ? ' grid__editor--right' : ''}`}
      aria-label={`New value of ${column}`}
      autoFocus
      rows={1}
      spellCheck={false}
      value={text}
      onChange={(event) => setText(event.target.value)}
      onKeyDown={onKeyDown}
      onBlur={() => finish(text, 'none')}
      onFocus={(event) => event.currentTarget.select()}
    />
  )
}

import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { beforeEach, describe, expect, test, vi } from 'vitest'
import { commands } from '../bindings'
import { ApiKeyField } from './ApiKeyField'

vi.mock('../bindings', async () =>
  (await import('../test/mockBindings')).createBindingsMock(),
)

describe('ApiKeyField', () => {
  beforeEach(() => {
    vi.clearAllMocks()
  })

  test('the Enter key stores the key and does not submit the form around the field', async () => {
    const user = userEvent.setup()
    const onSubmit = vi.fn()
    render(
      <form aria-label="Settings" onSubmit={onSubmit}>
        <ApiKeyField />
      </form>,
    )

    await user.type(
      screen.getByLabelText('API key of Anthropic'),
      'sk-test{Enter}',
    )

    expect(commands.assistantKeySet).toHaveBeenCalledWith('sk-test')
    expect(onSubmit).not.toHaveBeenCalled()
  })
})

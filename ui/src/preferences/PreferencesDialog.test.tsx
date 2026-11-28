import { act, render, screen, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { beforeEach, describe, expect, test, vi } from 'vitest'
import { resetAiConnectionStore } from '../aiConnections/aiConnectionStore'
import { commands } from '../bindings'
import { PreferencesDialog } from './PreferencesDialog'
import { resetShellStore, useShellStore } from '../shell/shellStore'
import { useThemeStore } from '../theme/themeStore'
import { DEFAULT_PREFERENCES, usePreferencesStore } from './preferencesStore'

vi.mock('../bindings', async () =>
  (await import('../test/mockBindings')).createBindingsMock(),
)

const preferencesSave = vi.mocked(commands.preferencesSave)

describe('PreferencesDialog', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    resetShellStore()
    resetAiConnectionStore()
    useThemeStore.getState().setTheme('light')
    usePreferencesStore.setState({
      preferences: DEFAULT_PREFERENCES,
      error: null,
    })
  })

  test('shows the stored preferences', () => {
    render(<PreferencesDialog onClose={() => {}} />)

    expect(screen.getByLabelText(/Font size/)).toHaveValue(14)
    expect(screen.getByLabelText(/Tab width/)).toHaveValue(2)
    expect(screen.getByLabelText('Show line numbers')).toBeChecked()
    expect(screen.getByLabelText('Wrap long lines')).not.toBeChecked()
    expect(screen.getByLabelText(/Keep the query history/)).toHaveValue(90)
  })

  test('stores the changes and uses the values that the backend returns', async () => {
    const user = userEvent.setup()
    const onClose = vi.fn()
    const changed = {
      editor: {
        font_size: 18,
        tab_width: 2,
        line_numbers: true,
        word_wrap: true,
      },
      history_retention_days: 90,
      guardrails: {
        development: 'risky' as const,
        staging: 'risky' as const,
        production: 'always' as const,
      },
      assistant: { model: 'claude-opus-5-5' as const, rows_for_ai: 100 },
      check_for_updates: true,
      slow_query_ms: 1000,
    }
    preferencesSave.mockResolvedValue({ status: 'ok', data: changed })
    render(<PreferencesDialog onClose={onClose} />)

    await user.click(screen.getByRole('tab', { name: 'Editor' }))
    await user.clear(screen.getByLabelText(/Font size/))
    await user.type(screen.getByLabelText(/Font size/), '18')
    await user.click(screen.getByLabelText('Wrap long lines'))
    await user.click(screen.getByRole('button', { name: 'Save' }))

    expect(preferencesSave).toHaveBeenCalledWith(changed)
    expect(usePreferencesStore.getState().preferences).toEqual(changed)
    expect(onClose).toHaveBeenCalled()
  })

  test('shows the confirmation rule of each environment', () => {
    render(<PreferencesDialog onClose={() => {}} />)

    expect(screen.getByLabelText('Development connections')).toHaveValue(
      'risky',
    )
    expect(screen.getByLabelText('Staging connections')).toHaveValue('risky')
    expect(screen.getByLabelText('Production connections')).toHaveValue(
      'always',
    )
  })

  test('stores a changed confirmation rule for one environment', async () => {
    const user = userEvent.setup()
    preferencesSave.mockImplementation(async (preferences) => ({
      status: 'ok',
      data: preferences as never,
    }))
    render(<PreferencesDialog onClose={() => {}} />)

    await user.click(screen.getByRole('tab', { name: 'Ask before a run' }))
    await user.selectOptions(
      screen.getByLabelText('Staging connections'),
      'Before each run',
    )
    await user.click(screen.getByRole('button', { name: 'Save' }))

    expect(preferencesSave).toHaveBeenCalledWith({
      ...DEFAULT_PREFERENCES,
      guardrails: {
        development: 'risky',
        staging: 'always',
        production: 'always',
      },
    })
  })

  test('does not store the changes when the user cancels', async () => {
    const user = userEvent.setup()
    const onClose = vi.fn()
    render(<PreferencesDialog onClose={onClose} />)

    await user.click(screen.getByRole('tab', { name: 'Editor' }))
    await user.click(screen.getByLabelText('Wrap long lines'))
    await user.click(screen.getByRole('button', { name: 'Cancel' }))

    expect(preferencesSave).not.toHaveBeenCalled()
    expect(onClose).toHaveBeenCalled()
  })

  test('the tab "AI assistant" shows the default AI connection, and opens the AI connections on top', async () => {
    const user = userEvent.setup()
    const onClose = vi.fn()
    vi.mocked(commands.aiConnectionsLoad).mockResolvedValue({
      status: 'ok',
      data: [
        {
          connection: {
            id: 'anthropic',
            name: 'Claude',
            provider: 'anthropic',
            shown_models: ['claude-opus-5-5'],
            default_model: 'claude-opus-5-5',
            show_new_models: true,
          },
          has_key: true,
          is_default: true,
        },
      ],
    })
    render(<PreferencesDialog onClose={onClose} />)

    await user.click(screen.getByRole('tab', { name: 'AI assistant' }))
    const panel = screen.getByRole('tabpanel', { name: 'AI assistant' })
    expect(
      await within(panel).findByText(/Default connection:/),
    ).toHaveTextContent(
      'Default connection: Claude. Default model: claude-opus-5-5.',
    )

    await user.click(
      within(panel).getByRole('button', { name: 'Manage AI connections…' }),
    )

    const dialog = await screen.findByRole('dialog', { name: 'AI connections' })
    // The preferences stay open below, with their changes.
    expect(
      screen.getByRole('dialog', { name: 'Preferences', hidden: true }),
    ).toBeInTheDocument()
    await user.click(
      within(dialog).getByRole('button', {
        name: 'Preferences › AI assistant',
      }),
    )
    expect(screen.queryByRole('dialog', { name: 'AI connections' })).toBeNull()
    expect(onClose).not.toHaveBeenCalled()
  })

  test('stores the number of rows for the AI and tells the production rule', async () => {
    const user = userEvent.setup()
    preferencesSave.mockResolvedValue({
      status: 'ok',
      data: DEFAULT_PREFERENCES,
    })
    render(<PreferencesDialog onClose={() => {}} />)

    await user.click(screen.getByRole('tab', { name: 'AI assistant' }))
    const rows = screen.getByLabelText(/Rows for “Ask about these rows”/)
    expect(rows).toHaveValue(100)
    expect(
      screen.getByText(/A production connection never sends rows/),
    ).toBeVisible()
    await user.clear(rows)
    await user.type(rows, '250')
    await user.click(screen.getByRole('button', { name: 'Save' }))

    expect(preferencesSave).toHaveBeenCalledWith({
      ...DEFAULT_PREFERENCES,
      assistant: { ...DEFAULT_PREFERENCES.assistant, rows_for_ai: 250 },
    })
  })

  test('applies the theme, the density, and the layout on Save', async () => {
    const user = userEvent.setup()
    preferencesSave.mockResolvedValue({
      status: 'ok',
      data: DEFAULT_PREFERENCES,
    })
    render(<PreferencesDialog onClose={() => {}} />)

    // The focus starts on the selected tab.
    expect(screen.getByRole('tab', { name: 'Appearance' })).toHaveFocus()
    await user.click(screen.getByRole('radio', { name: 'Neon' }))
    const density = screen.getByRole('radiogroup', { name: 'Density' })
    await user.click(within(density).getByRole('radio', { name: 'Compact' }))
    await user.selectOptions(screen.getByLabelText('Layout'), 'simple')
    // Nothing changes before Save.
    expect(document.documentElement.dataset.theme).toBe('light')
    await user.click(screen.getByRole('button', { name: 'Save' }))

    expect(document.documentElement.dataset.theme).toBe('neon')
    expect(document.documentElement.dataset.density).toBe('compact')
    expect(useShellStore.getState().layoutId).toBe('simple')
    expect(useShellStore.getState().panels.sidebar).toBe(false)
  })

  test('the close button and Cancel do not apply the appearance', async () => {
    const user = userEvent.setup()
    const onClose = vi.fn()
    render(<PreferencesDialog onClose={onClose} />)

    await user.click(screen.getByRole('radio', { name: 'Dark' }))
    await user.click(screen.getByRole('button', { name: 'Close the dialog' }))

    expect(onClose).toHaveBeenCalled()
    expect(document.documentElement.dataset.theme).toBe('light')
    expect(preferencesSave).not.toHaveBeenCalled()
  })

  test('groups the sections in tabs and shows one tab at a time', async () => {
    const user = userEvent.setup()
    render(<PreferencesDialog onClose={() => {}} />)

    const tabs = screen.getAllByRole('tab')
    expect(tabs.map((tab) => tab.textContent)).toEqual([
      'Appearance',
      'Editor',
      'Ask before a run',
      'AI assistant',
      'Connectors',
      'Updates',
    ])
    expect(screen.getByRole('tabpanel')).toHaveAccessibleName('Appearance')
    expect(screen.getByLabelText(/Font size/)).not.toBeVisible()

    await user.click(screen.getByRole('tab', { name: 'Editor' }))

    expect(screen.getByRole('tab', { name: 'Editor' })).toHaveAttribute(
      'aria-selected',
      'true',
    )
    expect(screen.getByRole('tabpanel')).toHaveAccessibleName('Editor')
    expect(screen.getByLabelText(/Font size/)).toBeVisible()
  })

  test('the arrow keys, Home, and End select a different tab', async () => {
    const user = userEvent.setup()
    render(<PreferencesDialog onClose={() => {}} />)
    const tab = (name: string) => screen.getByRole('tab', { name })

    await user.keyboard('{ArrowRight}')
    expect(tab('Editor')).toHaveFocus()
    expect(tab('Editor')).toHaveAttribute('aria-selected', 'true')

    await user.keyboard('{End}')
    expect(tab('Updates')).toHaveFocus()

    await user.keyboard('{ArrowRight}')
    expect(tab('Appearance')).toHaveFocus()

    await user.keyboard('{ArrowLeft}')
    expect(tab('Updates')).toHaveFocus()

    await user.keyboard('{Home}')
    expect(tab('Appearance')).toHaveAttribute('aria-selected', 'true')
  })

  test('keeps the changes of a tab when the user selects a different tab', async () => {
    const user = userEvent.setup()
    preferencesSave.mockResolvedValue({
      status: 'ok',
      data: DEFAULT_PREFERENCES,
    })
    render(<PreferencesDialog onClose={() => {}} />)

    await user.click(screen.getByRole('tab', { name: 'Editor' }))
    await user.click(screen.getByLabelText('Wrap long lines'))
    await user.click(screen.getByRole('tab', { name: 'Updates' }))
    await user.click(screen.getByRole('button', { name: 'Save' }))

    expect(preferencesSave).toHaveBeenCalledWith({
      ...DEFAULT_PREFERENCES,
      editor: { ...DEFAULT_PREFERENCES.editor, word_wrap: true },
    })
  })

  test('selects the tab of a field that is not valid', async () => {
    const user = userEvent.setup()
    render(<PreferencesDialog onClose={() => {}} />)
    const fontSize = screen.getByLabelText(/Font size/)

    await user.click(screen.getByRole('tab', { name: 'Editor' }))
    await user.clear(fontSize)
    await user.click(screen.getByRole('tab', { name: 'Updates' }))
    // jsdom does not check the form on submit. A browser fires the same events.
    act(() => {
      fontSize.closest('form')?.reportValidity()
    })

    expect(screen.getByRole('tab', { name: 'Editor' })).toHaveAttribute(
      'aria-selected',
      'true',
    )
    expect(fontSize).toBeVisible()
  })
})

import { beforeEach, describe, expect, test } from 'vitest'
import { normalizeSettings, STANDARD_SETTINGS } from './layout/layoutModel'
import { canHide, resetShellStore, useShellStore } from './shellStore'

const store = () => useShellStore.getState()

beforeEach(() => {
  resetShellStore()
})

describe('the editor panel', () => {
  test('shows in each layout of an earlier version', () => {
    // A stored layout of an earlier version has no `editor`.
    const earlier = {
      ...STANDARD_SETTINGS,
      panels: {
        sidebar: true,
        assistant: false,
        results: true,
        statusBar: true,
      },
    } as unknown as Parameters<typeof normalizeSettings>[0]

    expect(normalizeSettings(earlier).panels.editor).toBe(true)
  })

  test('a layout without the editor and without the results gets the editor back', () => {
    const settings = normalizeSettings({
      ...STANDARD_SETTINGS,
      panels: { ...STANDARD_SETTINGS.panels, editor: false, results: false },
    })

    expect(settings.panels.editor).toBe(true)
  })

  test('hides when the results show in their own panel', () => {
    store().togglePanel('editor')

    expect(store().panels.editor).toBe(false)
    expect(store().panels.results).toBe(true)
  })

  test('cannot hide when it is the last panel of the work area', () => {
    store().togglePanel('results')
    expect(canHide(store(), 'editor')).toBe(false)

    store().togglePanel('editor')

    expect(store().panels.editor).toBe(true)
  })

  test('cannot hide when the results are a tab in the editor', () => {
    store().setResultsPosition('tab')

    expect(canHide(store(), 'editor')).toBe(false)
  })

  test('shows again when the results hide or become a tab', () => {
    store().togglePanel('editor')
    store().togglePanel('results')
    expect(store().panels).toMatchObject({ editor: true, results: false })

    store().togglePanel('results')
    store().togglePanel('editor')
    store().setResultsPosition('tab')
    expect(store().panels.editor).toBe(true)
  })
})

describe('a maximized panel', () => {
  test('fills the window until the user restores the panels', () => {
    store().toggleMaximize('results')
    expect(store().maximized).toBe('results')

    store().toggleMaximize('results')
    expect(store().maximized).toBeNull()
  })

  test('a different panel replaces the maximized panel', () => {
    store().toggleMaximize('results')
    store().toggleMaximize('editor')

    expect(store().maximized).toBe('editor')
  })

  test('a hidden panel shows when it is maximized', () => {
    store().togglePanel('assistant')
    store().togglePanel('assistant')
    expect(store().panels.assistant).toBe(false)

    store().toggleMaximize('assistant')

    expect(store().panels.assistant).toBe(true)
    expect(store().maximized).toBe('assistant')
  })

  test('the layout returns when the maximized panel hides', () => {
    store().toggleMaximize('sidebar')
    store().togglePanel('sidebar')

    expect(store().maximized).toBeNull()
  })

  test('a different layout ends the maximized panel', () => {
    store().toggleMaximize('editor')
    store().applyLayout('simple')

    expect(store().maximized).toBeNull()
  })

  test('is not stored with the layout', () => {
    store().toggleMaximize('results')

    expect(store().layoutId).toBe('standard')
    expect(
      JSON.parse(localStorage.getItem('tabloxide.shell') ?? '{}'),
    ).not.toHaveProperty('maximized')
  })
})

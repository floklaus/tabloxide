import { describe, expect, test } from 'vitest'

// jsdom has no layout and no scrollbars. This file checks the rules of the style
// sheets directly. A measurement in WebKitGTK 2.52 on 2026-11-28 gave these facts:
// without a rule, a scrollbar lies over the content and uses no space. With
// `scrollbar-gutter` or `scrollbar-width`, it also uses no space. Only a scrollbar
// with a `::-webkit-scrollbar` rule gets its own space.

const sheets = import.meta.glob('../**/*.css', {
  query: '?raw',
  import: 'default',
  eager: true,
}) as Record<string, string>
const base = sheets['../index.css']

/** Returns the body of the first rule with exactly this selector. */
function rule(selector: string): string {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
  const found = new RegExp(`(?:^|\\n)${escaped}\\s*\\{([^}]*)\\}`).exec(base)
  if (!found) throw new Error(`no rule ${selector}`)
  return found[1]
}

describe('the scrollbars', () => {
  test('have their own space in each scroll area, so that they do not cover content', () => {
    const bar = rule('::-webkit-scrollbar')

    expect(bar).toMatch(/width:\s*var\(--scrollbar-size\)/)
    expect(bar).toMatch(/height:\s*var\(--scrollbar-size\)/)
    expect(base).toMatch(/--scrollbar-size:\s*\d+px/)
  })

  test('have a thumb with the colour of a control boundary, which each theme makes visible', () => {
    expect(rule('::-webkit-scrollbar-thumb')).toContain(
      'var(--color-control-border)',
    )
    expect(rule('::-webkit-scrollbar-thumb:hover')).toContain(
      'var(--color-text-muted)',
    )
  })

  test('no style sheet uses a property that switches the scrollbar rules off', () => {
    // In Chromium, these standard properties replace the `::-webkit-scrollbar` rules.
    for (const [path, css] of Object.entries(sheets)) {
      expect(css, path).not.toMatch(/scrollbar-(width|color)\s*:/)
    }
  })
})

import { describe, expect, test } from 'vitest'
import { featuresText, priceText, tokensText } from './modelFormat'

describe('modelFormat', () => {
  test('writes a number of tokens in a short form', () => {
    expect(tokensText(1_000_000)).toBe('1M')
    expect(tokensText(128_000)).toBe('128K')
    expect(tokensText(8_192)).toBe('8.2K')
    expect(tokensText(512)).toBe('512')
    expect(tokensText(null)).toBe('—')
  })

  test('gives the price of a model of the list, and "Unknown" for each other model', () => {
    expect(priceText('claude-opus-5-5')).toBe('$4 / $20')
    expect(priceText('claude-haiku-5-5')).toBe('$0.10 / $0.50')
    expect(priceText('claude-next')).toBe('Unknown')
  })

  test('writes the features as words', () => {
    const features = { thinking: true, image_input: true, effort: true }

    expect(featuresText(features)).toBe('Thinking, images')
    expect(featuresText({ ...features, thinking: false })).toBe('Images')
    expect(
      featuresText({ ...features, thinking: false, image_input: false }),
    ).toBe('—')
  })
})

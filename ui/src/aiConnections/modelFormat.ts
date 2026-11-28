import type { ModelFeatures, ModelInfo } from './aiTypes'

/**
 * The prices of the models in US dollars for one million tokens: input and output.
 * The service does not give prices. Thus this list is in the application, and a
 * model that is not here shows "Unknown". The prices are those of the Claude API
 * on 2026-11-03.
 */
const PRICES: Record<string, [input: number, output: number]> = {
  'claude-fable-5-2': [8, 40],
  'claude-mythos-5-2': [8, 40],
  'claude-fable-5-1': [10, 50],
  'claude-mythos-5-1': [10, 50],
  'claude-fable-5': [10, 50],
  'claude-opus-5-5': [4, 20],
  'claude-opus-5': [5, 25],
  'claude-opus-4-8': [5, 25],
  'claude-opus-4-7': [5, 25],
  'claude-opus-4-6': [5, 25],
  'claude-sonnet-5-5': [2, 10],
  'claude-sonnet-5': [2, 10],
  'claude-sonnet-4-6': [3, 15],
  'claude-haiku-5-5': [0.1, 0.5],
  'claude-haiku-4-5': [1, 5],
}

const THOUSAND = 1000
const MILLION = 1_000_000

/** Writes a number of tokens in a short form, for example "1M", "128K", or "200K". */
export function tokensText(tokens: number | null): string {
  if (tokens === null) return '—'
  if (tokens >= MILLION) return `${trim(tokens / MILLION)}M`
  if (tokens >= THOUSAND) return `${trim(tokens / THOUSAND)}K`
  return String(tokens)
}

/** One decimal place at most, and no ".0". */
function trim(value: number): string {
  return String(Math.round(value * 10) / 10)
}

function dollars(value: number): string {
  // A price below one dollar shows its cents, for example "$0.10".
  return value < 1 ? `$${value.toFixed(2)}` : `$${trim(value)}`
}

/** The price of a model for one million tokens, for example "$4 / $20". */
export function priceText(modelId: string): string {
  const price = PRICES[modelId]
  return price ? `${dollars(price[0])} / ${dollars(price[1])}` : 'Unknown'
}

/** The features of a model as words, for example "Thinking, images". */
export function featuresText(features: ModelFeatures): string {
  const words = [
    features.thinking ? 'thinking' : null,
    features.image_input ? 'images' : null,
  ].filter((word): word is string => word !== null)
  if (words.length === 0) return '—'
  const text = words.join(', ')
  return text.charAt(0).toUpperCase() + text.slice(1)
}

/** The context size and the price of a model in one line, for a list of models. */
export function modelSummary(model: ModelInfo): string {
  return `${tokensText(model.context_tokens)} context · ${priceText(model.id)}`
}

export function countText(count: number, one: string, many: string): string {
  return count === 1 ? `1 ${one}` : `${count} ${many}`
}

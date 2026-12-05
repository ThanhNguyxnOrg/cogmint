import { describe, expect, it } from 'vitest'
import { syncPricing } from './sync-pricing.mjs'

const now = new Date('2026-12-01T12:00:00Z')
const bundled = {
  updated_at: '2026-11-01T00:00:00Z',
  models: [{
    model_id: 'claude-sonnet',
    provider: 'anthropic',
    input_per_mtok: 3,
    output_per_mtok: 15,
    cache_read_per_mtok: 0.3,
    cache_write_per_mtok: 3.75,
    aboveContextTokens: 200_000,
    cacheWriteAbovePerMtok: 7.5,
  }, {
    model_id: 'local-model',
    provider: 'custom',
    input_per_mtok: 1,
    output_per_mtok: 2,
    cache_read_per_mtok: 0,
    cache_write_per_mtok: 0,
  }],
}
const liteModel = {
  litellm_provider: 'anthropic',
  mode: 'chat',
  input_cost_per_token: 0.000002,
  output_cost_per_token: 0.000012,
}
const lite = {
  'claude-sonnet': { ...liteModel, input_cost_per_token_above_200k_tokens: 0.000004 },
  'claude-sonnet-20261001': liteModel,
  'claude-sonnet-2026-10-01': liteModel,
  'claude-deprecated': { ...liteModel, deprecation_date: '2026-11-30' },
  'claude-embedding': { ...liteModel, mode: 'embedding' },
  'claude-invalid': { ...liteModel, input_cost_per_token: -0.000001 },
  'claude-new': liteModel,
  'claude-revived': { ...liteModel, deprecation_date: '2026-11-30' },
}
const textModel = { modalities: { output: ['text'] }, cost: { input: 7, output: 21 } }
const fallback = {
  anthropic: { models: { 'claude-sonnet': textModel, 'claude-revived': textModel } },
  'github-copilot': { models: { 'claude-sonnet': textModel } },
  openrouter: { models: { '~google/gemini-pro-latest': textModel } },
  'google-vertex-anthropic': { models: {
    'claude-sonnet@20261001': textModel,
    'claude-sonnet@20260703': { ...textModel, status: 'deprecated' },
  } },
  'different-provider': { models: {
    'claude-sonnet': textModel,
    'provider-only': { ...textModel, cost: { input: 0, output: 1, context_over_200k: { output: 2 } } },
    'image-model': { ...textModel, modalities: { output: ['image'] } },
  } },
}

describe('syncPricing', () => {
  it('merges both sources without conflating rates from different providers', () => {
    const result = syncPricing(bundled, lite, fallback, now)
    const prices = new Map(result.models.map(model => [model.model_id, model]))
    expect(result.updated_at).toBe('2026-12-01T00:00:00Z')
    expect(prices.get('claude-sonnet')).toMatchObject({
      input_per_mtok: 2,
      output_per_mtok: 12,
      cache_read_per_mtok: 0.3,
      aboveContextTokens: 200_000,
      inputAbovePerMtok: 4,
      cacheWriteAbovePerMtok: 7.5,
    })
    expect(prices.get('github-copilot/claude-sonnet').input_per_mtok).toBe(7)
    expect(prices.get('openrouter/~google/gemini-pro-latest').input_per_mtok).toBe(7)
    expect(prices.get('google-vertex-anthropic/claude-sonnet@20261001').input_per_mtok).toBe(7)
    expect(prices.get('claude-revived').input_per_mtok).toBe(7)
    expect(prices.get('different-provider/provider-only')).toMatchObject({
      input_per_mtok: 0,
      output_per_mtok: 1,
      cache_read_per_mtok: 0,
      aboveContextTokens: 200_000,
      outputAbovePerMtok: 2,
    })
    expect(prices.get('local-model')).toEqual(bundled.models[1])
    for (const id of ['claude-sonnet-20261001', 'claude-sonnet-2026-10-01',
      'google-vertex-anthropic/claude-sonnet@20260703', 'claude-deprecated',
      'claude-embedding', 'claude-invalid', 'different-provider/image-model']) {
      expect(prices.has(id)).toBe(false)
    }
  })

  it('keeps a matching pending proposal and does not rewrite a current catalog', () => {
    const updated = syncPricing(bundled, lite, fallback, now)
    const nextDay = new Date('2026-12-02')
    expect(syncPricing(updated, lite, fallback, nextDay)).toBe(updated)
    expect(syncPricing(bundled, lite, fallback, nextDay, updated)).toEqual(updated)
  })

  it('rejects unusable upstream pricing', () => {
    expect(() => syncPricing(bundled, lite, {}, now)).toThrow('no valid token rates')
  })
})

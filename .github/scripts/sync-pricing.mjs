import { readFile, writeFile } from 'node:fs/promises'
import { pathToFileURL } from 'node:url'

const catalogPath = new URL('../../src-tauri/resources/pricing.json', import.meta.url)
const liteLlmUrl = 'https://raw.githubusercontent.com/BerriAI/litellm/main/model_prices_and_context_window.json'
const modelsDevUrl = 'https://models.dev/api.json'

const liteLlmProviders = new Map(Object.entries({
  gemini: 'google',
  github_copilot: 'github-copilot',
  dashscope: 'alibaba',
  moonshot: 'moonshotai',
  opencode_go: 'opencode-go',
  together_ai: 'togetherai',
  vertex_ai: 'google-vertex',
  'vertex_ai-anthropic_models': 'google-vertex-anthropic',
}))

// Only direct providers supply bare model IDs; gateways retain their own rates.
const directProviders = new Set([
  'alibaba', 'amazon-nova', 'anthropic', 'cohere', 'deepseek', 'google', 'meta',
  'minimax', 'mistral', 'moonshotai', 'nova', 'openai', 'xai', 'zai',
])

const rates = [
  ['input_per_mtok', 'input', 'input_cost_per_token', 'inputAbovePerMtok', 'inputPerMtok'],
  ['output_per_mtok', 'output', 'output_cost_per_token', 'outputAbovePerMtok', 'outputPerMtok'],
  ['cache_read_per_mtok', 'cache_read', 'cache_read_input_token_cost', 'cacheReadAbovePerMtok', 'cacheReadPerMtok'],
  ['cache_write_per_mtok', 'cache_write', 'cache_creation_input_token_cost', 'cacheWriteAbovePerMtok', 'cacheWritePerMtok'],
]

const isRecord = (value) => value !== null && typeof value === 'object' && !Array.isArray(value)
const isRate = (value) => Number.isFinite(value) && value >= 0
const cleanId = (value) => typeof value === 'string' && /^~?[a-z0-9][a-z0-9._:/@~-]*$/i.test(value)
const dated = /(?:^|[-.@])(?:20\d{6}|20\d{2}-\d{2}-\d{2})$/

function tokenRate(value) {
  const scaled = value * 1_000_000
  return isRate(value) && isRate(scaled) ? Number(scaled.toPrecision(12)) : undefined
}

function readRates(read) {
  return Object.fromEntries(rates.flatMap(([field, source, liteField, tierField]) => {
    const value = read(source, liteField)
    return isRate(value) ? [[field, value]] : []
  }))
}

function projectTier(threshold, tierRates) {
  const fields = rates.flatMap(([field, , , tierField]) =>
    isRate(tierRates[field]) ? [[tierField, tierRates[field]]] : [])
  return fields.length ? { aboveContextTokens: threshold, ...Object.fromEntries(fields) } : {}
}

function liteTier(model) {
  const tiers = new Set(Object.keys(model).flatMap(key => {
    const match = key.match(/^(?:input_cost_per_token|output_cost_per_token|cache_read_input_token_cost|cache_creation_input_token_cost)_above_([1-9]\d*)k_tokens$/)
    return match && isRate(model[key]) ? [Number(match[1])] : []
  }))
  if (!tiers.size) return {}
  const k = Math.min(...tiers)
  if (!Number.isSafeInteger(k * 1_000)) return {}
  return projectTier(k * 1_000, readRates((_, field) => tokenRate(model[`${field}_above_${k}k_tokens`])))
}

function modelsDevTier(cost) {
  const tier = (Array.isArray(cost.tiers) ? cost.tiers : [])
    .filter(t => t?.tier?.type === 'context' && Number.isSafeInteger(t.tier.size) && t.tier.size > 0)
    .sort((a, b) => a.tier.size - b.tier.size)[0]
  if (tier) return projectTier(tier.tier.size, readRates(field => tier[field]))
  return projectTier(200_000, readRates(field => cost.context_over_200k?.[field]))
}

function mergeFields(previous, next) {
  const merged = { ...previous, ...next }
  if (next.aboveContextTokens !== undefined && previous?.aboveContextTokens !== next.aboveContextTokens) {
    for (const [, , , key] of rates) {
      if (next[key] === undefined) delete merged[key]
    }
  }
  return merged
}

function addPrice(prices, provider, modelId, fields, tier, current) {
  for (const id of [`${provider}/${modelId}`, ...(directProviders.has(provider) ? [modelId] : [])]) {
    const previous = prices.get(id)
    if (previous && previous.provider !== provider) continue
    prices.set(id, {
      provider,
      fields: mergeFields(previous?.fields, { ...fields, ...tier }),
      current: current || previous?.current === true,
    })
  }
}

function readModelsDev(source) {
  const prices = new Map()
  for (const [provider, spec] of Object.entries(source)) {
    if (!cleanId(provider) || !isRecord(spec?.models)) continue
    for (const [modelId, model] of Object.entries(spec.models)) {
      const cost = model?.cost
      if (!cleanId(modelId) || !isRate(cost?.input) || !isRate(cost?.output)) continue
      if (!Array.isArray(model.modalities?.output) || !model.modalities.output.includes('text')) continue
      addPrice(prices, provider.toLowerCase(), modelId.toLowerCase(), readRates(field => cost[field]),
        modelsDevTier(cost), model.status !== 'deprecated')
    }
  }
  return prices
}

function readLiteLlm(source, today) {
  const prices = new Map()
  for (const [id, model] of Object.entries(source)) {
    if (id === 'sample_spec' || !cleanId(id) || !cleanId(model?.litellm_provider)) continue
    if (model.mode !== 'chat' && model.mode !== 'responses') continue
    const fields = readRates((_, field) => tokenRate(model[field]))
    if (!isRate(fields.input_per_mtok) || !isRate(fields.output_per_mtok)) continue
    const sourceProvider = model.litellm_provider
    const provider = liteLlmProviders.get(sourceProvider) ?? sourceProvider.replaceAll('_', '-')
    const prefixes = [sourceProvider, provider]
    const prefix = prefixes.find(name => id.startsWith(`${name}/`))
    const modelId = (prefix ? id.slice(prefix.length + 1) : id).toLowerCase()
    const expired = typeof model.deprecation_date === 'string' && model.deprecation_date <= today
    const current = !expired && model.deprecated !== true
    if (prefix || !id.includes('/')) {
      addPrice(prices, provider, modelId, fields, liteTier(model), current)
    } else {
      prices.set(modelId, { provider, fields: { ...fields, ...liteTier(model) }, current })
    }
  }
  return prices
}

const compare = (a, b) => a < b ? -1 : a > b ? 1 : 0
const sorted = (models) => [...models].sort((a, b) => compare(a.provider, b.provider) || compare(a.model_id, b.model_id))

function normalize(model) {
  if (!isRecord(model)) throw new Error('Invalid bundled model pricing')
  const { modelId, ...entry } = model
  entry.model_id ??= modelId
  for (const [field, , , , alias] of rates) {
    entry[field] ??= entry[alias]
    delete entry[alias]
  }
  if (!cleanId(entry.model_id) || !cleanId(entry.provider) || !rates.every(([field]) => isRate(entry[field]))) {
    throw new Error(`Invalid bundled model pricing: ${entry.model_id}`)
  }
  if ((entry.aboveContextTokens != null &&
       (!Number.isSafeInteger(entry.aboveContextTokens) || entry.aboveContextTokens <= 0)) ||
      rates.some(([, , , field]) => entry[field] != null && !isRate(entry[field]))) {
    throw new Error(`Invalid bundled pricing tier: ${entry.model_id}`)
  }
  return entry
}

function canonical(model) {
  const { model_id, provider, ...fields } = model
  return { model_id, provider, ...Object.fromEntries(Object.entries(fields).sort(([a], [b]) => compare(a, b))) }
}

export function syncPricing(catalog, liteLlm, modelsDev, now = new Date(), previous) {
  if (!Array.isArray(catalog?.models) || !catalog.models.length || !Number.isFinite(Date.parse(catalog.updated_at))) {
    throw new Error('Invalid bundled pricing catalog')
  }
  if (!isRecord(liteLlm) || !isRecord(modelsDev)) throw new Error('Invalid upstream pricing catalog')
  const today = now.toISOString().slice(0, 10)
  const preferred = readLiteLlm(liteLlm, today)
  const fallback = readModelsDev(modelsDev)
  if (!preferred.size || !fallback.size) throw new Error('Upstream pricing catalog has no valid token rates')

  const original = catalog.models.map(normalize)
  const models = new Map(original.map(model => [model.model_id.toLowerCase(), model]))
  if (models.size !== original.length) throw new Error('Duplicate bundled model IDs')
  for (const id of new Set([...preferred.keys(), ...fallback.keys()])) {
    const old = models.get(id)
    const primary = preferred.get(id)?.provider === old?.provider || !old
      ? preferred.get(id) : preferred.get(`${old.provider}/${id}`)
    const secondary = fallback.get(id)?.provider === old?.provider || !old
      ? fallback.get(id) : fallback.get(`${old.provider}/${id}`)
    if (!primary && !secondary) continue
    if (!old && !primary?.current && !secondary?.current) continue
    const preferredRate = primary && (primary.current || !secondary?.current) ? primary : secondary
    const alias = id.replace(dated, '')
    if (!old && alias !== id && [preferred.get(alias), fallback.get(alias)].some(price =>
      price?.current && price.provider === preferredRate.provider,
    )) continue
    const other = preferredRate === primary ? secondary : primary
    const fields = mergeFields(other?.provider === preferredRate.provider ? other.fields : undefined, preferredRate.fields)
    models.set(id, mergeFields(old ?? {
      model_id: id,
      provider: preferredRate.provider,
      cache_read_per_mtok: 0,
      cache_write_per_mtok: 0,
    }, fields))
  }

  const updated = sorted(models.values()).map(canonical)
  const content = JSON.stringify(updated)
  if (content === JSON.stringify(sorted(original).map(canonical))) return catalog
  const unchangedProposal = Array.isArray(previous?.models) && Number.isFinite(Date.parse(previous.updated_at)) &&
    content === JSON.stringify(sorted(previous.models.map(normalize)).map(canonical))
  return { ...catalog, updated_at: unchangedProposal ? previous.updated_at : `${today}T00:00:00Z`, models: updated }
}

async function fetchCatalog(url) {
  const response = await fetch(url, { signal: AbortSignal.timeout(30_000) })
  if (!response.ok) throw new Error(`Fetch from ${url} failed: HTTP ${response.status}`)
  return response.json()
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const previousPath = process.argv[2]
  const [catalog, liteLlm, modelsDev, previous] = await Promise.all([
    readFile(catalogPath, 'utf8').then(JSON.parse),
    fetchCatalog(liteLlmUrl),
    fetchCatalog(modelsDevUrl),
    previousPath ? readFile(previousPath, 'utf8').then(JSON.parse) : undefined,
  ])
  const updated = syncPricing(catalog, liteLlm, modelsDev, new Date(), previous)
  if (updated === catalog) {
    console.log(`Pricing is unchanged (${catalog.models.length} models)`)
  } else {
    const { models, ...metadata } = updated
    const header = JSON.stringify(metadata, null, 2).slice(0, -2)
    const rows = models.map(model => `    ${JSON.stringify(model)}`).join(',\n')
    await writeFile(catalogPath, `${header},\n  "models": [\n${rows}\n  ]\n}\n`)
    console.log(`Updated pricing (${catalog.models.length} → ${models.length} models)`)
  }
}

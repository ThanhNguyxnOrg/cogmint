import { fireEvent, render, screen } from '@testing-library/react'
import { listPricing } from '../../lib/tauri'
import { PricingSettingsModal } from './PricingSettingsModal'

vi.mock('../../lib/tauri', () => ({
  listPricing: vi.fn(),
  setPricingOverride: vi.fn(),
}))

test('large pricing catalogs render in batches and can be searched beyond the first batch', async () => {
  vi.mocked(listPricing).mockResolvedValue(Array.from({ length: 205 }, (_, i) => ({
    modelId: `provider/model-${i}`,
    provider: 'provider',
    inputPerMtok: 1,
    outputPerMtok: 2,
    cacheReadPerMtok: 0,
    cacheWritePerMtok: 0,
  })))
  render(<PricingSettingsModal open onClose={() => {}} />)
  await screen.findByText('provider/model-99')
  expect(screen.queryByText('provider/model-100')).not.toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Show more model prices' }))
  expect(screen.getByText('provider/model-100')).toBeInTheDocument()
  fireEvent.change(screen.getByRole('searchbox', { name: 'Filter model prices' }), {
    target: { value: 'MODEL-204' },
  })
  expect(screen.getByText('provider/model-204')).toBeInTheDocument()
  expect(screen.queryByText('provider/model-100')).not.toBeInTheDocument()
})

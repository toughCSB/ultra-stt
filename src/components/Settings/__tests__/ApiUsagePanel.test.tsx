import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { ApiUsagePanel } from '../ApiUsagePanel'
import { getApiUsageSummary, resetApiUsage, type ApiUsageRow } from '../../../lib/tauri'
import i18n from '../../../i18n'

vi.mock('../../../lib/tauri', () => ({ getApiUsageSummary: vi.fn(), resetApiUsage: vi.fn() }))

const row: ApiUsageRow = {
  stage: 'polish',
  model: 'gpt-6-luna',
  requestedTier: 'priority',
  appliedTier: 'priority',
  pricingVersion: '2026-11-17',
  attempts: 2,
  observedUsage: 1,
  unknownUsage: 1,
  pricedAttempts: 1,
  unpricedAttempts: 1,
  errors: 1,
  inputTokens: 100,
  outputTokens: 10,
  durationSeconds: 0,
  estimatedCost: 0.00003,
}

beforeEach(async () => {
  vi.resetAllMocks()
  await i18n.changeLanguage('en')
  vi.mocked(getApiUsageSummary).mockResolvedValue({ rows: [row], rateCatalogStatus: '2026-11-17' })
  vi.mocked(resetApiUsage).mockImplementation(async () => {
    const empty = { rows: [], rateCatalogStatus: '2026-11-17' }
    vi.mocked(getApiUsageSummary).mockResolvedValue(empty)
    return empty
  })
})
afterEach(cleanup)

describe('ApiUsagePanel', () => {
  it('warns that observed counters may be lost when persistence fails', async () => {
    vi.mocked(getApiUsageSummary).mockResolvedValue({
      rows: [row],
      rateCatalogStatus: '2026-11-17',
      persistenceWarning: true,
    })
    render(<ApiUsagePanel />)
    expect(await screen.findByRole('alert')).toHaveTextContent('have not been saved')
    expect(screen.getByText(/gpt-6-luna/)).toBeInTheDocument()
  })

  it('renders Korean tiers and duration without an unresolved interpolation or invented token totals', async () => {
    await i18n.changeLanguage('ko')
    vi.mocked(getApiUsageSummary).mockResolvedValue({
      rows: [
        {
          ...row,
          stage: 'stt',
          durationSeconds: 60,
          requestedTier: 'unknown',
          appliedTier: 'unknown',
        },
      ],
      rateCatalogStatus: '2026-11-17',
    })
    render(<ApiUsagePanel />)
    expect(
      await screen.findByText('요청 처리 등급: 미확인 · 실제 적용: 미확인'),
    ).toBeInTheDocument()
    expect(screen.getByText('관측된 음성 사용량: 60.0초')).toBeInTheDocument()
    expect(screen.queryByText(/\{\{/)).not.toBeInTheDocument()
    expect(screen.queryByText(/입력 100/)).not.toBeInTheDocument()
  })

  it('separates the priced subtotal from requests with unknown costs', async () => {
    render(<ApiUsagePanel />)
    expect(await screen.findByText(/gpt-6-luna/)).toBeInTheDocument()
    expect(screen.getByText(/priced requests only/)).toBeInTheDocument()
    expect(screen.getByText('1 requests have unconfirmed usage or pricing.')).toBeInTheDocument()
    expect(screen.getByText(/not your account bill/)).toBeInTheDocument()
  })

  it('requires confirmation before resetting local counters', async () => {
    render(<ApiUsagePanel />)
    await screen.findByText(/gpt-6-luna/)
    fireEvent.click(screen.getByRole('button', { name: 'Reset device counters' }))
    expect(resetApiUsage).not.toHaveBeenCalled()
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
    expect(resetApiUsage).not.toHaveBeenCalled()
    fireEvent.click(screen.getByRole('button', { name: 'Reset device counters' }))
    fireEvent.click(screen.getByRole('button', { name: 'Confirm reset' }))
    await waitFor(() => expect(resetApiUsage).toHaveBeenCalledOnce())
    expect(await screen.findByText(/No API requests have been recorded/)).toBeInTheDocument()
  })

  it('shows unconfirmed instead of zero dollars when usage is missing', async () => {
    vi.mocked(getApiUsageSummary).mockResolvedValue({
      rows: [
        { ...row, observedUsage: 0, pricedAttempts: 0, unpricedAttempts: 2, estimatedCost: null },
      ],
      rateCatalogStatus: '2026-11-17',
    })
    render(<ApiUsagePanel />)
    await screen.findByText(/gpt-6-luna/)
    expect(screen.getAllByText('Unconfirmed').length).toBeGreaterThan(0)
    expect(screen.queryByText(/\$0\.000000/)).not.toBeInTheDocument()
  })

  it('keeps the app available if local usage data cannot be loaded', async () => {
    vi.mocked(getApiUsageSummary).mockRejectedValue(new Error('private store unavailable'))
    render(<ApiUsagePanel />)
    expect(await screen.findByRole('alert')).toHaveTextContent('Dictation is still available')
  })

  it('ignores an old refresh that completes after the counters were reset', async () => {
    let finishOldRefresh:
      | ((value: { rows: ApiUsageRow[]; rateCatalogStatus: string }) => void)
      | undefined
    vi.mocked(getApiUsageSummary)
      .mockResolvedValueOnce({ rows: [row], rateCatalogStatus: '2026-11-17' })
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            finishOldRefresh = resolve
          }),
      )
    render(<ApiUsagePanel />)
    await screen.findByText(/gpt-6-luna/)
    fireEvent.click(screen.getByRole('button', { name: 'Refresh' }))
    await waitFor(() => expect(getApiUsageSummary).toHaveBeenCalledTimes(2))
    fireEvent.click(screen.getByRole('button', { name: 'Reset device counters' }))
    fireEvent.click(screen.getByRole('button', { name: 'Confirm reset' }))
    await screen.findByText(/No API requests have been recorded/)
    await act(async () => {
      finishOldRefresh?.({ rows: [row], rateCatalogStatus: '2026-11-17' })
    })
    expect(screen.queryByText(/gpt-6-luna/)).not.toBeInTheDocument()
  })
})

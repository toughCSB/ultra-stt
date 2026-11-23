import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { SuccessRecordingPolicyPanel } from './SuccessRecordingPolicyPanel'
import { getSuccessRecordingPolicy, setSuccessRecordingPolicy } from '../../lib/tauri'
import i18n from '../../i18n'

vi.mock('../../lib/tauri', () => ({
  getSuccessRecordingPolicy: vi.fn(),
  setSuccessRecordingPolicy: vi.fn(),
}))

beforeEach(async () => {
  vi.resetAllMocks()
  await i18n.changeLanguage('en')
  vi.mocked(getSuccessRecordingPolicy).mockResolvedValue('recent20Day24')
  vi.mocked(setSuccessRecordingPolicy).mockResolvedValue(undefined)
})
afterEach(cleanup)

describe('SuccessRecordingPolicyPanel', () => {
  it('shows the actual stored 20-record 24-hour policy with privacy limitations', async () => {
    render(<SuccessRecordingPolicyPanel onSaved={vi.fn()} />)
    const selector = await screen.findByRole('combobox')
    await waitFor(() => expect(selector).toBeEnabled())
    expect(selector).toHaveValue('recent20Day24')
    expect(screen.getByText(/Esc-cancelled audio is deleted immediately/)).toBeInTheDocument()
    expect(screen.getByText(/cleanup resumes at the next launch/)).toBeInTheDocument()
  })

  it('requires explicit confirmation before disabling and deleting successful originals', async () => {
    const onSaved = vi.fn()
    render(<SuccessRecordingPolicyPanel onSaved={onSaved} />)
    await waitFor(() => expect(screen.getByRole('combobox')).toBeEnabled())
    fireEvent.change(screen.getByRole('combobox'), { target: { value: 'off' } })
    fireEvent.click(screen.getByRole('button', { name: 'Save retention policy' }))
    expect(setSuccessRecordingPolicy).not.toHaveBeenCalled()
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
    expect(setSuccessRecordingPolicy).not.toHaveBeenCalled()
    fireEvent.click(screen.getByRole('button', { name: 'Save retention policy' }))
    fireEvent.click(
      screen.getByRole('button', { name: 'Turn off and delete successful originals' }),
    )
    await waitFor(() => expect(setSuccessRecordingPolicy).toHaveBeenCalledWith('off'))
    expect(await screen.findByRole('status')).toHaveTextContent('Retention policy saved')
    expect(onSaved).toHaveBeenCalledOnce()
  })

  it('does not claim success when saving or cleaning retained audio fails', async () => {
    const onSaved = vi.fn()
    vi.mocked(setSuccessRecordingPolicy).mockRejectedValue(new Error('cleanup denied'))
    render(<SuccessRecordingPolicyPanel onSaved={onSaved} />)
    await waitFor(() => expect(screen.getByRole('combobox')).toBeEnabled())
    fireEvent.change(screen.getByRole('combobox'), { target: { value: 'recent5OneHour' } })
    fireEvent.click(screen.getByRole('button', { name: 'Save retention policy' }))
    expect(await screen.findByRole('alert')).toHaveTextContent('could not be completed')
    expect(screen.queryByRole('status')).not.toBeInTheDocument()
    expect(onSaved).not.toHaveBeenCalled()
  })
})

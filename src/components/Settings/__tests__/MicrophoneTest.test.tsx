import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { MicrophoneTest } from '../MicrophoneTest'
import { testMicrophoneInput, type MicrophoneTestResult } from '../../../lib/tauri'
import { useAppStore } from '../../../stores/appStore'
import i18n from '../../../i18n'

vi.mock('../../../lib/tauri', () => ({ testMicrophoneInput: vi.fn() }))

describe('MicrophoneTest', () => {
  beforeEach(async () => {
    vi.resetAllMocks()
    await i18n.changeLanguage('en')
    useAppStore.setState({ pipelineState: 'idle' })
  })
  afterEach(cleanup)

  it('samples only after a click and reports the measured device and signal', async () => {
    let finish!: (value: MicrophoneTestResult) => void
    vi.mocked(testMicrophoneInput).mockReturnValue(
      new Promise((resolve) => {
        finish = resolve
      }),
    )
    render(<MicrophoneTest />)
    expect(testMicrophoneInput).not.toHaveBeenCalled()
    fireEvent.click(screen.getByRole('button', { name: 'Test microphone for 3 seconds' }))
    const pending = screen.getByRole('button', { name: 'Listening… speak now' })
    expect(pending).toBeDisabled()
    fireEvent.click(pending)
    await act(async () =>
      finish({
        deviceName: 'USB Microphone',
        sampleRate: 48000,
        peakDbfs: -26.8,
        hasSignal: true,
        sampleCount: 48000,
      }),
    )
    expect(testMicrophoneInput).toHaveBeenCalledTimes(1)
    expect(screen.getByText('Sound detected.')).toBeInTheDocument()
    expect(screen.getByText(/USB Microphone/)).toHaveTextContent('-26.8 dBFS')
  })

  it('distinguishes quiet input from device errors and clears an old result', async () => {
    vi.mocked(testMicrophoneInput)
      .mockResolvedValueOnce({
        deviceName: 'Microphone',
        sampleRate: 44100,
        peakDbfs: -90,
        hasSignal: false,
        sampleCount: 48000,
      })
      .mockRejectedValueOnce('microphone_unavailable: device disconnected')
    render(<MicrophoneTest />)
    const start = screen.getByRole('button', { name: 'Test microphone for 3 seconds' })
    fireEvent.click(start)
    expect(await screen.findByText(/Little or no sound/)).toBeInTheDocument()
    fireEvent.click(start)
    expect(await screen.findByRole('alert')).toHaveTextContent('device disconnected')
    expect(screen.queryByText(/Little or no sound/)).toBeNull()
  })

  it('keeps the test disabled during dictation and Ask', () => {
    useAppStore.setState({ pipelineState: 'recording' })
    render(<MicrophoneTest />)
    const button = screen.getByRole('button')
    expect(button).toBeDisabled()
    act(() => useAppStore.setState({ pipelineState: 'ask_recording' }))
    expect(button).toBeDisabled()
    expect(testMicrophoneInput).not.toHaveBeenCalled()
  })

  it('reports a missing sample stream separately from a quiet microphone', async () => {
    vi.mocked(testMicrophoneInput).mockRejectedValueOnce('microphone_no_samples')
    render(<MicrophoneTest />)
    fireEvent.click(screen.getByRole('button', { name: 'Test microphone for 3 seconds' }))
    expect(await screen.findByRole('alert')).toHaveTextContent('No audio samples arrived.')
    expect(screen.queryByText(/Little or no sound/)).toBeNull()
  })
})

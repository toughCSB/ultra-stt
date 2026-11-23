import { useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Loader2, Mic } from 'lucide-react'
import { testMicrophoneInput, type MicrophoneTestResult } from '../../lib/tauri'
import { useAppStore } from '../../stores/appStore'

export function MicrophoneTest() {
  const { t } = useTranslation()
  const pipelineBusy = useAppStore((state) => state.pipelineState !== 'idle')
  const pending = useRef(false)
  const [running, setRunning] = useState(false)
  const [result, setResult] = useState<MicrophoneTestResult | null>(null)
  const [error, setError] = useState<string | null>(null)

  async function measure() {
    if (pipelineBusy || pending.current) return
    pending.current = true
    setRunning(true)
    setResult(null)
    setError(null)
    try {
      setResult(await testMicrophoneInput())
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause))
    } finally {
      pending.current = false
      setRunning(false)
    }
  }

  return (
    <section
      aria-label={t('micTest.title')}
      className="space-y-2 rounded-xl border border-border bg-bg-secondary p-4"
    >
      <h3 className="text-sm font-semibold">{t('micTest.title')}</h3>
      <p className="text-xs text-text-secondary">{t('micTest.hint')}</p>
      <button
        type="button"
        disabled={running || pipelineBusy}
        aria-busy={running}
        onClick={() => void measure()}
        className="inline-flex items-center gap-2 rounded-lg border border-border px-3 py-2 text-sm hover:border-accent/50 disabled:opacity-50"
      >
        {running ? (
          <Loader2 size={15} className="motion-safe:animate-spin" aria-hidden="true" />
        ) : (
          <Mic size={15} aria-hidden="true" />
        )}
        {t(running ? 'micTest.running' : 'micTest.start')}
      </button>
      <div aria-live="polite" className="text-xs">
        {result && (
          <>
            <p className={result.hasSignal ? 'text-success' : 'text-text-secondary'}>
              {t(result.hasSignal ? 'micTest.signal' : 'micTest.quiet')}
            </p>
            <p className="mt-1 text-text-secondary">
              {result.deviceName} · {result.sampleRate.toLocaleString()} Hz ·{' '}
              {result.peakDbfs.toFixed(1)} dBFS
            </p>
          </>
        )}
        {pipelineBusy && !running && <p>{t('micTest.busy')}</p>}
        {error && (
          <p role="alert" className="text-error">
            {error === 'microphone_busy' ? (
              t('micTest.busy')
            ) : error === 'microphone_no_samples' ? (
              t('micTest.noSamples')
            ) : (
              <>
                {t('micTest.error')} {error.replace(/^microphone_[a-z_]+:\s*/, '')}
              </>
            )}
          </p>
        )}
      </div>
    </section>
  )
}

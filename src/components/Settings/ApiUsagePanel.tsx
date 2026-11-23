import { useCallback, useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { getApiUsageSummary, resetApiUsage, type ApiUsageSummary } from '../../lib/tauri'

export function ApiUsagePanel() {
  const { t, i18n } = useTranslation()
  const [summary, setSummary] = useState<ApiUsageSummary | null>(null)
  const [loading, setLoading] = useState(true)
  const [resetting, setResetting] = useState(false)
  const [confirmReset, setConfirmReset] = useState(false)
  const [failed, setFailed] = useState(false)
  const [revision, setRevision] = useState(0)
  const epoch = useRef(0)
  const number = (value: number) => value.toLocaleString(i18n?.language ?? 'en')
  const cost = (value: number | null) => {
    if (value === null || !Number.isFinite(value)) return t('apiUsage.unknown')
    if (value > 0 && value < 0.000001) return t('apiUsage.belowMinimum')
    return value.toLocaleString(i18n?.language ?? 'en', {
      style: 'currency',
      currency: 'USD',
      minimumFractionDigits: 6,
      maximumFractionDigits: 6,
    })
  }

  useEffect(() => {
    let cancelled = false
    const load = async () => {
      const requestedEpoch = epoch.current
      try {
        const value = await getApiUsageSummary()
        if (!cancelled && epoch.current === requestedEpoch) {
          setSummary(value)
          setFailed(false)
        }
      } catch {
        if (!cancelled && epoch.current === requestedEpoch) setFailed(true)
      } finally {
        if (!cancelled) setLoading(false)
      }
    }
    void load()
    const interval = window.setInterval(() => void load(), 10000)
    return () => {
      cancelled = true
      window.clearInterval(interval)
    }
  }, [revision])

  const reset = useCallback(async () => {
    epoch.current += 1
    setResetting(true)
    try {
      const value = await resetApiUsage()
      setSummary(value)
      setConfirmReset(false)
      setFailed(false)
      setRevision((current) => current + 1)
    } catch {
      setFailed(true)
    } finally {
      setResetting(false)
    }
  }, [])

  const rows = summary?.rows ?? []
  const attempts = rows.reduce((total, row) => total + row.attempts, 0)
  const unknown = rows.reduce((total, row) => total + row.unpricedAttempts, 0)
  const priced = rows.reduce((total, row) => total + row.pricedAttempts, 0)
  const subtotal =
    priced === 0 ? null : rows.reduce((total, row) => total + (row.estimatedCost ?? 0), 0)

  return (
    <section
      aria-label={t('apiUsage.title')}
      className="space-y-3 rounded-xl border border-border bg-bg-secondary p-4"
    >
      <h3 className="text-sm font-semibold">{t('apiUsage.title')}</h3>
      <p className="text-xs leading-relaxed text-text-secondary">{t('apiUsage.scope')}</p>
      {loading ? (
        <p role="status" className="text-xs">
          {t('apiUsage.loading')}
        </p>
      ) : (
        summary && (
          <>
            <div className="flex flex-wrap gap-5 text-sm">
              <p>
                {t('apiUsage.attempts')}: <strong>{number(attempts)}</strong>
              </p>
              <p>
                {t(unknown > 0 ? 'apiUsage.partialSubtotal' : 'apiUsage.subtotal')}:{' '}
                <strong>{cost(subtotal)}</strong>
              </p>
            </div>
            {unknown > 0 && (
              <p className="text-xs text-text-secondary">
                {t('apiUsage.unpriced', { count: unknown })}
              </p>
            )}
            {rows.length === 0 && (
              <p className="text-xs text-text-secondary">{t('apiUsage.empty')}</p>
            )}
            <ul className="space-y-2">
              {rows.map((row) => (
                <li
                  key={`${row.stage}:${row.model}:${row.requestedTier}:${row.appliedTier}:${row.pricingVersion}`}
                  className="rounded-lg bg-bg-primary p-3 text-xs"
                >
                  <div className="flex flex-wrap justify-between gap-2 font-medium">
                    <span>
                      {row.stage === 'stt' || row.stage === 'transcription'
                        ? t('apiUsage.stt')
                        : t('apiUsage.polish')}{' '}
                      · {row.model}
                    </span>
                    <span>{cost(row.estimatedCost)}</span>
                  </div>
                  <p className="mt-1 text-text-secondary">
                    {row.observedUsage > 0
                      ? t(row.durationSeconds > 0 ? 'apiUsage.audioRow' : 'apiUsage.tokensRow', {
                          attempts: number(row.attempts),
                          input: number(row.inputTokens),
                          output: number(row.outputTokens),
                          seconds: row.durationSeconds.toFixed(1),
                        })
                      : t('apiUsage.unknown')}
                  </p>
                  <p className="mt-1 text-text-secondary">
                    {t('apiUsage.tier', {
                      requested:
                        !row.requestedTier || row.requestedTier === 'unknown'
                          ? t('apiUsage.unknown')
                          : row.requestedTier,
                      applied:
                        !row.appliedTier || row.appliedTier === 'unknown'
                          ? t('apiUsage.unknown')
                          : row.appliedTier,
                    })}
                  </p>
                  <p className="mt-1 text-text-tertiary">
                    {t('apiUsage.pricingDate', { date: row.pricingVersion })}
                  </p>
                  {(row.unpricedAttempts > 0 || row.errors > 0) && (
                    <p className="mt-1 text-text-secondary">
                      {t('apiUsage.rowUncertain', {
                        unknown: row.unpricedAttempts,
                        errors: row.errors,
                      })}
                    </p>
                  )}
                </li>
              ))}
            </ul>
            <p className="text-[11px] text-text-tertiary">
              {t('apiUsage.pricingDate', { date: summary.rateCatalogStatus })} ·{' '}
              <a
                className="text-accent underline"
                href="https://developers.openai.com/api/docs/pricing"
                target="_blank"
                rel="noopener noreferrer"
              >
                {t('apiUsage.source')}
              </a>
            </p>
          </>
        )
      )}
      {(failed || summary?.persistenceWarning) && (
        <p role="alert" className="text-xs text-error">
          {t(summary?.persistenceWarning ? 'apiUsage.notSaved' : 'apiUsage.failed')}
        </p>
      )}
      <div className="flex flex-wrap gap-3 text-xs">
        <button
          type="button"
          disabled={resetting}
          onClick={() => {
            epoch.current += 1
            setRevision((current) => current + 1)
          }}
          className="text-accent disabled:opacity-50"
        >
          {t('apiUsage.refresh')}
        </button>
        <button
          type="button"
          disabled={loading || resetting || (!failed && rows.length === 0)}
          onClick={() => setConfirmReset(true)}
          className="text-text-secondary disabled:opacity-50"
        >
          {t('apiUsage.reset')}
        </button>
      </div>
      {confirmReset && (
        <div className="space-y-2 rounded-lg border border-border p-3 text-xs">
          <p>{t('apiUsage.resetNotice')}</p>
          <div className="flex gap-4">
            <button
              type="button"
              disabled={resetting}
              onClick={() => void reset()}
              className="text-error disabled:opacity-50"
            >
              {t('apiUsage.confirmReset')}
            </button>
            <button type="button" disabled={resetting} onClick={() => setConfirmReset(false)}>
              {t('apiUsage.cancel')}
            </button>
          </div>
        </div>
      )}
    </section>
  )
}

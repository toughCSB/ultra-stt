import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import {
  getSuccessRecordingPolicy,
  setSuccessRecordingPolicy,
  type SuccessRecordingPolicy,
} from '../../lib/tauri'

export function SuccessRecordingPolicyPanel({ onSaved }: { onSaved: () => void }) {
  const { t } = useTranslation()
  const [current, setCurrent] = useState<SuccessRecordingPolicy | null>(null)
  const [draft, setDraft] = useState<SuccessRecordingPolicy>('recent20Day24')
  const [busy, setBusy] = useState(false)
  const [failed, setFailed] = useState(false)
  const [confirmOff, setConfirmOff] = useState(false)
  const [saved, setSaved] = useState(false)
  const [revision, setRevision] = useState(0)

  useEffect(() => {
    let cancelled = false
    const load = async () => {
      try {
        const policy = await getSuccessRecordingPolicy()
        if (!cancelled) {
          setCurrent(policy)
          setDraft(policy)
          setFailed(false)
        }
      } catch {
        if (!cancelled) setFailed(true)
      }
    }
    void load()
    return () => {
      cancelled = true
    }
  }, [revision])

  const save = async () => {
    setBusy(true)
    setSaved(false)
    try {
      await setSuccessRecordingPolicy(draft)
      setCurrent(draft)
      setConfirmOff(false)
      setFailed(false)
      setSaved(true)
      onSaved()
    } catch {
      setFailed(true)
      const actual = await getSuccessRecordingPolicy().catch(() => current)
      setCurrent(actual)
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="my-3 space-y-2 rounded-lg border border-border bg-bg-primary p-3 text-xs">
      <label className="flex flex-wrap items-center gap-3">
        <span className="font-medium">{t('successRecording.title')}</span>
        <select
          aria-label={t('successRecording.title')}
          value={draft}
          disabled={busy || current === null}
          onChange={(event) => {
            setDraft(event.target.value as SuccessRecordingPolicy)
            setConfirmOff(false)
            setSaved(false)
          }}
          className="rounded border border-border bg-bg-secondary px-2 py-1.5"
        >
          <option value="recent20Day24">{t('successRecording.day')}</option>
          <option value="recent5OneHour">{t('successRecording.hour')}</option>
          <option value="off">{t('successRecording.off')}</option>
        </select>
        <button
          type="button"
          disabled={busy || current === null || draft === current}
          onClick={() => (draft === 'off' ? setConfirmOff(true) : void save())}
          className="text-accent disabled:opacity-50"
        >
          {t('successRecording.save')}
        </button>
      </label>
      <p className="leading-relaxed text-text-secondary">{t('successRecording.privacy')}</p>
      <p className="leading-relaxed text-text-secondary">{t('successRecording.cleanup')}</p>
      {saved && (
        <p role="status" className="text-accent">
          {t('successRecording.saved')}
        </p>
      )}
      {failed && (
        <div role="alert" className="text-error">
          {t('successRecording.failed')}{' '}
          <button
            type="button"
            onClick={() => setRevision((value) => value + 1)}
            disabled={busy}
            className="underline"
          >
            {t('successRecording.reload')}
          </button>
        </div>
      )}
      {confirmOff && (
        <div className="space-y-2 border-t border-border pt-2">
          <p>{t('successRecording.confirmNotice')}</p>
          <div className="flex gap-4">
            <button
              type="button"
              disabled={busy}
              onClick={() => void save()}
              className="text-error disabled:opacity-50"
            >
              {t('successRecording.confirmOff')}
            </button>
            <button type="button" disabled={busy} onClick={() => setConfirmOff(false)}>
              {t('successRecording.cancel')}
            </button>
          </div>
        </div>
      )}
    </div>
  )
}

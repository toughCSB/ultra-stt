import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Check } from 'lucide-react'
import { useAppStore, type PolishStyle } from '../stores/appStore'
import { chooseQuickStyle } from '../lib/tauri'
import { POLISH_MODES } from '../lib/polishStyles'
import modeArt from '../assets/brand/polish-modes.png'

const styles = POLISH_MODES.filter((style) => style.value !== 'original')

export function QuickStyles({ compact = false }: { compact?: boolean }) {
  const { t } = useTranslation()
  const selected = useAppStore((s) => s.quickStyle)
  const live = useAppStore((s) => s.liveTyping)
  const state = useAppStore((s) => s.pipelineState)
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState(false)
  const recording = state === 'recording'
  const select = async (style: PolishStyle) => {
    const clear = style === selected
    if (saving || (clear && recording && !live)) return
    setSaving(true)
    setError(false)
    try {
      // The backend broadcasts the accepted choice to both windows.
      await chooseQuickStyle(clear ? null : style, recording)
    } catch {
      setError(true)
    } finally {
      setSaving(false)
    }
  }

  return (
    <div
      role="group"
      aria-label={t('settings.polishModeTitle')}
      className={compact ? 'quick-styles quick-styles-inline' : 'quick-styles'}
      onPointerDown={(event) => event.stopPropagation()}
      onPointerUp={(event) => event.stopPropagation()}
    >
      {styles.map((style) => (
        <button
          type="button"
          key={style.value}
          aria-pressed={style.value === selected}
          disabled={saving || (!recording && state !== 'idle')}
          title={t(style.descriptionKey)}
          onClick={(event) => {
            event.stopPropagation()
            void select(style.value)
          }}
        >
          {!compact && (
            <span
              className="quick-art"
              aria-hidden="true"
              style={{ backgroundImage: `url(${modeArt})`, backgroundPosition: style.position }}
            />
          )}
          {selected === style.value && <Check size={13} aria-hidden="true" />}
          <span>{t(style.labelKey)}</span>
        </button>
      ))}
      {error && <span role="alert">{t('settings.polishModeError')}</span>}
    </div>
  )
}

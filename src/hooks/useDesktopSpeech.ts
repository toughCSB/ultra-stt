import { useEffect, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'

/** Availability only. Shared credentials never enter a WebView. */
export function useDesktopSpeech() {
  const [available, setAvailable] = useState<[boolean, boolean]>([false, false])
  useEffect(() => {
    let active = true
    void (async () => {
      try {
        const result = await invoke<[boolean, boolean]>('desktop_speech_options')
        if (active && Array.isArray(result)) setAvailable(result)
      } catch {
        // Older hosts support only the two original engines.
      }
    })()
    return () => {
      active = false
    }
  }, [])
  return { gemini: available[0], cohere: available[1] }
}

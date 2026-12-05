import { useState } from 'react'
import { openUrl } from '@tauri-apps/plugin-opener'
import { pickDictationFile } from '../../lib/tauri'
import { useSettingsStore } from '../../stores/useSettingsStore'
import { Btn } from '../ui/Primitives'

export function DictationPanel() {
  const dictation = useSettingsStore((s) => s.dictation)
  const setDictation = useSettingsStore((s) => s.setDictation)
  const [error, setError] = useState<string | null>(null)

  const browse = async (kind: 'binary' | 'model') => {
    setError(null)
    try {
      const path = await pickDictationFile(kind)
      if (path !== null) setDictation(kind === 'binary' ? { binaryPath: path } : { modelPath: path })
    } catch {
      setError('Could not open the file picker. Enter the full path instead.')
    }
  }

  const openDownload = async (url: string) => {
    setError(null)
    try {
      await openUrl(url)
    } catch {
      setError(`Open this URL in your browser: ${url}`)
    }
  }

  const inputClass = 'min-w-0 flex-1 rounded border border-line bg-sunken px-2.5 py-1.5 text-[12px] text-fg'

  return (
    <div className="space-y-4 text-[12px]">
      <p className="text-fg-2">
        Dictation runs offline with whisper.cpp. COGMINT does not upload or save microphone audio, and
        it never downloads a model automatically.
      </p>
      <div className="flex flex-wrap gap-2">
        <Btn variant="ghost" onClick={() => void openDownload('https://github.com/ggml-org/whisper.cpp/releases')}>
          Open whisper.cpp releases
        </Btn>
        <Btn variant="ghost" onClick={() => void openDownload('https://huggingface.co/ggerganov/whisper.cpp/tree/main')}>
          Open Whisper model downloads
        </Btn>
      </div>
      <div className="space-y-1">
        <label className="block font-medium text-fg" htmlFor="dictation-binary">whisper-cli executable (v1.9.6 or later)</label>
        <div className="flex gap-2">
          <input id="dictation-binary" value={dictation.binaryPath} className={inputClass}
            onChange={(e) => setDictation({ binaryPath: e.target.value })} />
          <Btn variant="ghost" aria-label="Browse for whisper-cli" onClick={() => void browse('binary')}>Browse</Btn>
        </div>
      </div>
      <div className="space-y-1">
        <label className="block font-medium text-fg" htmlFor="dictation-model">Whisper model file</label>
        <div className="flex gap-2">
          <input id="dictation-model" value={dictation.modelPath} className={inputClass}
            onChange={(e) => setDictation({ modelPath: e.target.value })} />
          <Btn variant="ghost" aria-label="Browse for a Whisper model" onClick={() => void browse('model')}>Browse</Btn>
        </div>
        <p className="text-fg-3">Try ggml-base.bin for multilingual dictation or ggml-base.en.bin for English only.</p>
      </div>
      <div className="space-y-1">
        <label className="block font-medium text-fg" htmlFor="dictation-language">Spoken language</label>
        <input id="dictation-language" value={dictation.language} className={inputClass}
          placeholder="auto" aria-describedby="dictation-language-help"
          onChange={(e) => setDictation({ language: e.target.value })} />
        <p id="dictation-language-help" className="text-fg-3">Use auto to detect the language, or a code like en or vi.</p>
      </div>
      {error && <p role="alert" className="text-attn">{error}</p>}
    </div>
  )
}

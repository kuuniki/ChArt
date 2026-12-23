let audio: AudioContext | null = null

/** Browsers allow sound only after the first click or key, so the engine wakes up with it. */
export function readySound(): void {
  const wake = () => {
    audio ??= new AudioContext()
    if (audio.state === 'suspended') void audio.resume()
  }
  addEventListener('pointerdown', wake, { once: true })
  addEventListener('keydown', wake, { once: true })
}

/** Two soft notes, a fifth apart. */
export function chime(): void {
  if (!audio || audio.state !== 'running') return
  const start = audio.currentTime
  for (const [i, pitch] of [659.3, 987.8].entries()) {
    const tone = audio.createOscillator()
    const volume = audio.createGain()
    const at = start + i * 0.14
    tone.type = 'sine'
    tone.frequency.value = pitch
    volume.gain.setValueAtTime(0, at)
    volume.gain.linearRampToValueAtTime(0.18, at + 0.015)
    volume.gain.exponentialRampToValueAtTime(0.001, at + 0.7)
    tone.connect(volume).connect(audio.destination)
    tone.start(at)
    tone.stop(at + 0.75)
  }
}

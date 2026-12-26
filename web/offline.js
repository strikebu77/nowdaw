// A job has a fresh copy of the Rust engine and receives immutable project
// data. Closing this worker also cancels a render inside a tight DSP loop.
import init, { OfflineRenderer } from './pkg/nowdaw.js'

const ready = init()
const progress = value => self.postMessage({progress:value})
let engine, gain, analyze
self.onmessage = async ({data}) => {
  try {
    await ready
    if (data.type === 'init') {
      engine = new OfflineRenderer(data.project, data.settings)
      gain = data.gain
      analyze = data.analyze
    } else if (data.type === 'source') {
      engine.source(data.id, data.pcm)
    } else if (data.type === 'run') {
      if (analyze) {
        self.postMessage({analysis:JSON.parse(engine.analyze(progress))})
      } else {
        const wav = engine.wav(gain, progress)
        self.postMessage({wav}, [wav.buffer])
      }
    }
  } catch (error) {
    self.postMessage({error:String(error)})
    self.close()
  }
}

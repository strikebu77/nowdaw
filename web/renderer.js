// The worker owns an independent instance of the same Rust engine. Only
// three audio packets are in circulation and none passes through the UI.
import init, { AudioRenderer } from './pkg/nowdaw.js'

let engine, packets = 0, missed = 0
let pending = []
function receive({data}) {
  switch (data.type) {
    case 'init':
      engine = new AudioRenderer(data.rate, data.settings)
      break
    case 'source':
      engine.source(data.id, data.name, data.rate, data.pcm)
      break
    case 'project':
      engine.project(data.json, data.reset)
      break
    case 'controls':
      engine.controls(data.json, data.target)
      break
    case 'midi':
      engine.midi(...data.bytes)
      break
    case 'input':
      engine.input(data.on)
      break
    case 'port': {
      const port = data.port
      port.onmessage = ({ data: packet }) => {
        if (typeof packet === 'number') { missed += packet; return }
        engine.render(packet, missed)
        missed = 0
        port.postMessage(packet, [packet.buffer])
        if (++packets % 2 === 0) {
          const capture = engine.capture()
          self.postMessage({report:engine.report(), capture}, [capture.buffer])
        }
      }
      break
    }
  }
}

self.onmessage = e => pending.push(e)
init().then(() => {
  self.onmessage = receive
  for (const e of pending) receive(e)
  pending = null
}).catch(error => { self.postMessage({error:String(error)}) })

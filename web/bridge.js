// Device and file adapters only. Rust owns the session, renderer, edits, and UI.
let engine, midi, failed = false
const files = []
export function createAudio(settings) {
  const ctx = new AudioContext({ latencyHint: "interactive" })
  let worker
  try {
    worker = new Worker(new URL("./renderer.js", location.href), {type:"module", name:"NowDAW audio"})
  } catch (error) {
    ctx.close()
    throw error
  }
  engine = { ctx, worker, state: 0, sequence: 0, dead:false }
  failed = false
  worker.postMessage({type:"init",rate:ctx.sampleRate,settings})
  return ctx.sampleRate
}
export function sendProject(json, reset) {
  engine.worker.postMessage({type:"project", json, reset})
}
export function sendSource(id, name, rate, pcm) {
  engine.worker.postMessage({type:"source", id, name, rate, pcm},[pcm.buffer])
}
export function sendControls(json, target) {
  engine.worker.postMessage({type:"controls", json, target})
}
export async function connectAudio(report) {
  const e = engine
  const stop = error => {
    if (engine !== e || e.dead) return
    e.dead = failed = true
    console.error("Web Audio unavailable",error)
    e.node?.disconnect()
    e.worker.terminate()
    enableMic(false)
  }
  e.worker.onerror = stop
  e.worker.onmessage = ({data}) => {
    if (engine !== e || e.dead) return
    if (data.error) stop(data.error)
    else report(data.report,data.capture)
  }
  try {
    await e.ctx.audioWorklet.addModule(new URL("./output.js", location.href))
    if (engine !== e || e.dead) return
    const node = e.node = new AudioWorkletNode(e.ctx, "nowdaw", {
      numberOfInputs: 1, numberOfOutputs: 1, outputChannelCount: [2],
      channelCount: 2, channelCountMode: "explicit"
    })
    node.onprocessorerror = stop
    e.worker.postMessage({type:"port",port:node.port},[node.port])
    node.connect(e.ctx.destination)
    if (e.source) e.source.connect(node)
  } catch (error) { stop(error) }
}
export function closeAudio() {
  if (!engine) return
  enableMic(false)
  engine.node?.disconnect()
  engine.worker.terminate()
  engine.ctx.close()
  engine = null
  if (midi) {
    midi.onstatechange = null
    for (const input of midi.inputs.values()) input.onmidimessage = null
    midi = null
  }
}
export function audioFailed() { return !!engine?.dead }
export function resumeAudio() {
  if (engine?.ctx.state === "suspended") engine.ctx.resume().catch(() => { failed = true })
}
if (typeof window !== "undefined") for (const event of ["pointerdown", "keydown", "touchstart"]) {
  window.addEventListener(event, resumeAudio, { capture: true, passive: true })
}
export async function enableMic(on) {
  const e = engine
  const sequence = ++e.sequence
  e.source?.disconnect()
  e.stream?.getTracks().forEach(t => t.stop())
  e.stream = e.source = null
  e.state = 0
  if (e.dead) return
  e.worker.postMessage({type:'input',on:false})
  if (!on) return
  try {
    const stream = await navigator.mediaDevices.getUserMedia({
      audio: { echoCancellation: false, noiseSuppression: false, autoGainControl: false }
    })
    if (engine !== e || sequence !== e.sequence) {
      stream.getTracks().forEach(t => t.stop())
      return
    }
    e.stream = stream
    e.source = e.ctx.createMediaStreamSource(stream)
    if (e.node) e.source.connect(e.node)
    e.worker.postMessage({type:'input',on:true})
    e.state = 1
  } catch {
    if (engine === e && sequence === e.sequence) {
      e.stream?.getTracks().forEach(t => t.stop())
      e.state = -1
      failed = true
    }
  }
}
export function micState() { return engine?.state || 0 }
export function audioError() { const error = failed; failed = false; return error }
export async function enableMidi() {
  try {
    const e = engine
    const access = await navigator.requestMIDIAccess()
    if (engine !== e) return
    midi = access
    const bind = () => {
      for (const input of midi.inputs.values()) input.onmidimessage = ({ data }) => {
        const type = data[0] & 0xf0
        if (data.length >= 3 && (type === 0x80 || type === 0x90 || type === 0xb0 || type === 0xe0)) {
          e.worker.postMessage({type:"midi", bytes:[data[0], data[1], data[2]]})
        }
      }
    }
    midi.onstatechange = bind
    bind()
  } catch { failed = true }
}
export function pickFile(accept) {
  const input = document.createElement("input")
  input.type = "file"
  input.accept = accept
  input.oncancel = () => files.push({ error: "cancelled" })
  input.onchange = async () => {
    const f = input.files[0]
    if (!f) return input.oncancel()
    if (f.size > 800000000) {
      files.push({ error: "File exceeds the 800 MB import limit" })
      return
    }
    try {
      files.push({ name: f.name, bytes: new Uint8Array(await f.arrayBuffer()) })
    } catch {
      files.push({ error: "Could not read the selected file" })
    }
  }
  input.click()
}
export function fileError() { return files[0]?.error ? files.shift().error : "" }
export function fileName() { return files[0]?.name || "" }
export function fileData() { return files.shift().bytes }
export function download(name, bytes) {
  const href = URL.createObjectURL(new Blob([bytes], {type:"application/octet-stream"}))
  const link = document.createElement("a")
  link.download = name
  link.href = href
  link.click()
  setTimeout(() => URL.revokeObjectURL(href), 30000)
}
let offline
export function stopOffline() {
  offline?.worker.terminate()
  offline = undefined
}
export function startOffline(project, settings, name, gain) {
  stopOffline()
  const worker = new Worker(new URL('./offline.js', location.href), {type:'module', name:'NowDAW export'})
  const job = offline = {worker, status:{progress:0}}
  const finish = status => { job.status = status; worker.terminate() }
  worker.onerror = event => finish({error:event.message || 'Offline renderer failed'})
  worker.onmessage = ({data}) => {
    if (job !== offline) return
    if ('progress' in data) {
      job.status = data
    } else if (data.wav) {
      try {
        download(name, data.wav)
        finish('done')
      } catch (e) { finish({error:String(e)}) }
    } else {
      finish(data)
    }
  }
  worker.postMessage({type:'init', project, settings, gain, analyze:!name})
}
export function offlineSource(id, pcm) {
  offline.worker.postMessage({type:'source', id, pcm}, [pcm.buffer])
}
export function runOffline() { offline.worker.postMessage({type:'run'}) }
export function offlineStatus() { return JSON.stringify(offline.status) }
let dirty = false
export function setDirty(value) { dirty = value }
if (typeof window !== "undefined") window.addEventListener("beforeunload", e => {
  if (dirty) { e.preventDefault(); e.returnValue = "" }
})

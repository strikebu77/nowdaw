// Three transferable stereo packets circulate between the worklet and WASM.
// Refill each played packet with input as we go. When the main thread is
// busy we emit silence without queueing unbounded microphone messages.
class NowOutput extends AudioWorkletProcessor {
  constructor() {
    super()
    this.queue = new Array(3)
    this.head = this.ready = this.offset = this.skipped = 0
    this.active = null
    this.started = false
    this.port.onmessage = ({ data }) => {
      this.queue[(this.head + this.ready) % 3] = data
      this.ready++
    }
    for (let i = 0; i < 3; i++) {
      const packet = new Float32Array(1024)
      this.port.postMessage(packet, [packet.buffer])
    }
  }
  process(inputs, outputs) {
    const [left, right] = outputs[0]
    const [micL, micR] = inputs[0]
    for (let i = 0; i < left.length; i++) {
      if (!this.active && this.ready) {
        this.active = this.queue[this.head]
        this.head = (this.head + 1) % 3
        this.ready--
        this.started = true
      }
      const current = this.active
      if (!current) {
        if (this.started) this.skipped++
        left[i] = right[i] = 0
        continue
      }
      left[i] = current[this.offset]
      right[i] = current[this.offset + 1]
      current[this.offset++] = micL?.[i] ?? 0
      current[this.offset++] = (micR ?? micL)?.[i] ?? 0
      if (this.offset === current.length) {
        this.offset = 0
        this.active = null
        if (this.skipped) {
          this.port.postMessage(this.skipped)
          this.skipped = 0
        }
        this.port.postMessage(current, [current.buffer])
      }
    }
    return true
  }
}
registerProcessor("nowdaw", NowOutput)

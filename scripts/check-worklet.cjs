// Exercise the real worklet with a stalled renderer. Packets must stay
// bounded, preserve ordering and carry the correct stereo microphone data.
const vm = require('node:vm')
const fs = require('node:fs')
const path = require('node:path')
const assert = require('node:assert/strict')
const messages = []
class AudioWorkletProcessor {
  constructor() {
    this.port = {
      postMessage(data,transfer=[]) {
        messages.push(structuredClone(data,{transfer}))
      }
    }
  }
}
let Output
vm.runInNewContext(fs.readFileSync(path.resolve(__dirname,'../web/output.js'),'utf8'),{
  AudioWorkletProcessor, Float32Array,
  registerProcessor(name,impl) {assert.equal(name,'nowdaw');Output=impl}
})
const worklet = new Output()
function submit(packet,level) {
  packet.fill(level)
  worklet.port.onmessage({data:packet})
}
function step(n,output) {
  const block = value => new Float32Array(n).fill(value)
  const left=block(42), right=block(42)
  assert.ok(worklet.process([[block(0.25),block(-0.2)]],[[left,right]]))
  assert.ok(left.every(s=>s===output) && right.every(s=>s===output))
}
assert.equal(messages.length,3)
step(128,0)
const initial = messages.splice(0)
initial.forEach((packet,i)=>submit(packet,(i+1)/4))
for(let i=0;i<3;i++) {
  for (let k=0;k<4;k++) step(128,(i+1)/4)
}
assert.equal(messages.length,3)
for(const packet of messages) {
  assert.equal(packet.length,1024)
  assert.ok(packet.every((s,i)=>s===(i%2===0 ? 0.25:Math.fround(-0.2))))
}
for(let i=0; i<128; i++) step(128,0)
assert.equal(messages.length,3)
submit(messages.shift(),1)
step(256,1)
step(256,1)
assert.equal(messages.length,4)
assert.equal(messages[2],128*128)
assert.equal(messages.filter(x=>x instanceof Float32Array).length,3)
console.log("Worklet buffer pool, stereo capture and underrun accounting passed")

// Run after scripts/build-web.sh with playwright-core and Chromium installed.
const { chromium } = require(process.env.PLAYWRIGHT_CORE || 'playwright-core')
const http = require('node:http')
const fs = require('node:fs/promises')
const path = require('node:path')
const assert = require('node:assert/strict')
const web = process.env.WEB_ROOT ? path.resolve(process.env.WEB_ROOT) : path.resolve(__dirname, '../web')
const dest = path.resolve(__dirname, '../target/screens')
const types = { '.js': 'text/javascript', '.html': 'text/html', '.wasm': 'application/wasm', '.svg': 'image/svg+xml' }
function parseProject(bytes) {
  assert.equal(bytes.subarray(0,8).toString(), "NOWDAW\0\x01")
  const end = 12 + bytes.readUInt32LE(8)
  const project = JSON.parse(bytes.subarray(12,end))
  let at=end
  for (const asset of Object.values(project.assets)) {
    const n=bytes.readUInt32LE(at)
    at += 4
    asset.pcm=bytes.subarray(at,at+8*n)
    at += 8*n
  }
  assert.equal(at,bytes.length)
  return project
}
const server = http.createServer(async (req, res) => {
  try {
    const name = new URL(req.url, 'http://localhost').pathname
    const file = path.resolve(web, '.' + (name === '/' ? '/index.html' : name))
    if (!file.startsWith(web + path.sep)) throw new Error('Invalid path')
    const data = await fs.readFile(file)
    res.setHeader('Content-Type', types[path.extname(file)] || 'application/octet-stream')
    res.end(data)
  } catch { res.writeHead(404).end() }
})

async function run() {
  await fs.mkdir(dest, {recursive:true})
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve))
  const browser = await chromium.launch({headless:true, args:[
    '--enable-unsafe-swiftshader', '--use-fake-device-for-media-stream',
    '--use-fake-ui-for-media-stream'
  ]})
  let page
  try {
    page = await browser.newPage({viewport:{width:1440,height:920},deviceScaleFactor:1})
    const errors = []
    page.on('pageerror', e => { console.error(e); errors.push(String(e)) })
    page.on('console', m => { if (m.type() === 'error') {errors.push(m.text()); console.error(m.text())} })
    await page.addInitScript(() => {
      // Observe the worker's own transport reports instead of assuming
      // software-rendered Chromium runs its audio clock in wall time.
      window.Worker = class extends window.Worker {
        constructor(...args) {
          super(...args)
          this.addEventListener('message', ({data}) => {
            if (data.report) window.dawStatus = JSON.parse(data.report)
            if (data.analysis) window.dawAnalysis = data.analysis
            if ('progress' in data) window.dawProgress = data.progress
          })
        }
      }
      window.testTracks=[]
      navigator.requestMIDIAccess=async()=>{
        const port={name:'Test controller',id:'test'}
        window.testMidi = port
        return {inputs:new Map([[port.id, port]])}
      }
      navigator.mediaDevices.getUserMedia = async constraints => {
        if (!constraints.audio || constraints.video) throw Error('unexpected capture request')
        // Feed Web Audio's real MediaStream pipeline a known test signal. No
        // platform permissions or host capture devices are involved.
        const ctx = new AudioContext()
        const osc = ctx.createOscillator()
        const level = ctx.createGain()
        level.gain.value=0.2
        const { stream } = osc.connect(level).connect(ctx.createMediaStreamDestination())
        osc.start()
        await ctx.resume()
        window.testSource=ctx
        window.testTracks.push(...stream.getTracks())
        return stream
      }
    })
    await page.goto('http://127.0.0.1:' + server.address().port)
    await page.waitForSelector('#loading', {state:'detached',timeout:15000})
    const worker = page.workers().find(w=>w.url().endsWith('renderer.js')) || await page.waitForEvent('worker',{ timeout:5000 })
    await worker.evaluate(() => {
      self.audioStats = { blocks:0, peak:0, bad:false }
      const post = MessagePort.prototype.postMessage
      MessagePort.prototype.postMessage = function (data, ...rest) {
        if (data instanceof Float32Array && data.length === 1024) {
          self.audioStats.blocks++
          let stereo = false, audible = false
          for (let i=0; i<data.length; i+=2) {
            if (data[i] !== data[i+1]) stereo = true
            if (data[i] !== 0 || data[i+1] !== 0) audible = true
          }
          self.audioStats.stereo = stereo
          self.audioStats.audible = audible
          for (const s of data) {
            if (!Number.isFinite(s)) self.audioStats.bad = true
            self.audioStats.peak = Math.max(self.audioStats.peak, Math.abs(s))
          }
        }
        return post.call(this, data, ...rest)
      }
    })
    const statsNow = () => worker.evaluate(()=>self.audioStats)
    const capture = () => page.waitForFunction(()=>window.dawStatus?.recording && window.dawStatus.frame>12000, null,{timeout:15000})
    const shot = async name => {
      await page.waitForTimeout(340)
      await page.screenshot({path:path.join(dest, name+'.png')})
    }
    // Let the canvas process each pointer state even on software-rendered CI runners.
    const settle = ms => Promise.all([
      page.waitForTimeout(ms),
      page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))))
    ])
    const click=async (x,y) => {
      await page.mouse.move(x,y)
      await settle(90)
      await page.mouse.down()
      await settle(90)
      await page.mouse.up()
      await settle(220)
    }
    const download=async (x,y) => {
      const [d] = await Promise.all([page.waitForEvent('download',{timeout:30000}),click(x,y)])
      console.log('Downloaded',d.suggestedFilename())
      return fs.readFile(await d.path())
    }
    await shot('studio')
    const clean = await download(367,32)
    if (process.argv.includes('--portable')) {
      // Use the desktop executable as an independent reader and renderer.
      // The input has real PCM, editable synth parts and non-grid boundaries.
      const {spawnSync}=require('node:child_process')
      const binary=process.env.NOWDAW_BIN || path.resolve(__dirname,'../target/debug/nowdaw'+(process.platform==='win32'?'.exe':''))
      const folder=await fs.mkdtemp(path.join(dest,'portable-'))
      const runAgent=(source,requests)=>{
        const input=requests.map(([method,params],id)=>JSON.stringify({jsonrpc:'2.0',id,method,params})).join('\n')+'\n'
        const proc=spawnSync(binary,['agent',source,'--dir',folder],{input,encoding:'utf8',timeout:45000})
        if(proc.error) throw proc.error
        assert.equal(proc.status,0,proc.stderr)
        const replies=proc.stdout.trim().split('\n').map(line=>JSON.parse(line))
        assert.equal(replies.length,requests.length)
        return replies.map((reply,id)=>{
          assert.equal(reply.id,id)
          assert.ok(!reply.error,reply.error?.message)
          return reply.result
        })
      }
      const ids=parseProject(clean).tracks.map(t=>t.id)
      const [, , nativeMix]=runAgent('--demo',[
        ['apply',{if_revision:0,ops:[
          {op:'project',name:'Portability'},
          {op:'tempo_map',bpm:112,changes:[{beat:11.375,bpm:126},{beat:31.5,bpm:116}]},
          {op:'meter_map',meter:{beats:4,unit:4},changes:[{beat:16,meter:{beats:7,unit:8}}]},
          {op:'mix',track:ids[1],midi_channel:16},
          {op:'automation',track:ids[2],lane:'pan',points:[{beat:0,value:0.19},{beat:13.125,value:-0.75}]}
        ]}],
        ['save',{file:'native.now'}],
        ['render',{file:'native.wav'}]
      ])
      const source=await fs.readFile(path.join(folder,'native.now'))
      await click(209,32)
      const [chooser]=await Promise.all([page.waitForEvent('filechooser',{timeout:5000}),click(221,107)])
      await chooser.setFiles({ name:'Native.now', mimeType:'application/octet-stream',buffer:source })
      await page.waitForTimeout(600)
      const saved=await download(367,32)
      assert.equal(parseProject(saved).name,'Portability')
      assert.ok(source.equals(saved),'native .now changed in browser')
      await click(1357,32)
      const wav=await download(880,591)
      const native=await fs.readFile(path.join(folder,'native.wav'))
      assert.equal(native.length,nativeMix.frames*6+44)
      assert.deepEqual(native.subarray(0,44),wav.subarray(0,44))
      assert.equal(wav.length,native.length)
      let peak=0,delta=0,energy=0
      for(let i=44;i<wav.length;i+=3){
        const a=native.readIntLE(i,3)/8388608
        const b=wav.readIntLE(i,3)/8388608
        peak=Math.max(peak,Math.abs(a))
        delta=Math.max(delta,Math.abs(a-b))
        energy+=(a-b)**2
      }
      const rms=Math.sqrt(energy/(2*nativeMix.frames))
      console.log('Native and browser PCM comparison',{frames:nativeMix.frames,peak,delta,rms})
      assert.ok(peak>0.1 && delta<0.0001 && rms<0.00001)
      await click(78,192)
      const changed=await download(367,32)
      await fs.writeFile(path.join(folder,'browser.now'),changed)
      const [loaded]=runAgent(path.join(folder,'browser.now'),[['inspect',{notes:false,track:ids[0]}]])
      assert.equal(loaded.project.tracks[0].mute,true)
      assert.equal(loaded.project.name,'Portability')
      assert.deepEqual(errors,[])
      console.log('Native and web project interchange passed in both directions')
      return
    }
    if (process.argv.includes('--midi-in')) {
      await click(1300,32)
      await click(855,344)
      await shot('midi-setup')
      await click(685,418) // Web MIDI
      await shot('midi-selected')
      await click(862,690)
      await page.waitForFunction(()=>typeof window.testMidi?.onmidimessage==='function',null,{timeout:5000})
      await click(269,606)
      await click(1190,651)
      await shot('midi-input')
      await click(1157,749) // keys on 1
      await click(126,314)
      await click(92,230)
      await click(1190,651)
      await click(1208,823) // bass on 10
      await click(126,253)
      await shot('midi-routing')
      const before = await download(367,32)
      const armed = parseProject(before).tracks.filter(t=>t.armed)
      assert.deepEqual(armed.map(t=>t.midi_channel),[10,1])
      await click(627,32)
      await capture()
      const play=async (...messages)=>{
        const from=await page.evaluate(messages=>{
          for(const data of messages) window.testMidi.onmidimessage({data:new Uint8Array(data)})
          return window.dawStatus.frame
        },messages)
        await page.waitForFunction(f=>window.dawStatus.frame>=f+5600,from,{timeout:6000})
      }
      await play([0x90,60,92],[0xb0,64,127],[0x99,60,105],[0x91,81,114])
      await play([0x80,60,0],[0x89,60,0],[0x81,81,0],[0xe0,0,90])
      await shot('midi-live')
      await play([0xb0,64,0])
      await click(538,32)
      await page.waitForTimeout(420)
      const after=parseProject(await download(367,32)).tracks.filter(t=>t.armed)
      assert.deepEqual(after.map(t=>t.clips.length),armed.map(t=>t.clips.length+1))
      const [bass,keys]=after.map(t=>t.clips.at(-1).content)
      assert.deepEqual([bass,keys].map(c=>c.notes.map(n=>[n.key,n.velocity])),[[[60,105]],[[60,92]]])
      assert.ok(keys.notes[0].length>bass.notes[0].length+0.12)
      assert.equal(bass.controllers?.length || 0,0)
      assert.equal(keys.controllers[0].value,3328)
      await page.keyboard.press('Control+z')
      await page.waitForTimeout(420)
      assert.deepEqual(await download(367,32),before)
      await page.keyboard.press('v')
      await page.setViewportSize({width:860,height:560})
      await shot('midi-small')
      assert.deepEqual(errors,[])
      console.log('Recorded independent performances on channels 1 and 10 and ignored unarmed channel 2')
      return
    }
    if (process.argv.includes('--sampler')) {
      const command = async text => {
        await page.keyboard.press('Control+/')
        await page.waitForTimeout(420)
        await page.keyboard.insertText(text)
        await page.waitForTimeout(305)
        await page.keyboard.press('Enter')
        await page.waitForTimeout(430)
      }
      await click(348,184)
      await command('slice to drum kit')
      await shot('slices')
      const kit=parseProject(await download(367,32))
      assert.equal(kit.tracks.length,8)
      assert.equal(Object.keys(kit.tracks.at(-1).instrument.pads).length,8)
      assert.equal(kit.tracks.at(-1).clips[0].content.notes.length,8)
      assert.ok(kit.tracks[0].clips[0].muted)
      assert.deepEqual(kit.assets,parseProject(clean).assets)
      await page.mouse.click(100,674,{button:'right'})
      await shot('zone')
      await click(619,541)
      await click(680,541)
      await page.mouse.move(525,411)
      await page.mouse.down()
      await page.mouse.move(507,411,{steps:10})
      await page.mouse.up()
      await page.waitForTimeout(300)
      await click(477,342)
      await page.waitForFunction(()=>window.dawStatus?.preview?.[1]>9600,null,{timeout:8500})
      await shot('zone-playing')
      await click(535,305)
      await page.waitForFunction(()=>window.dawStatus?.preview===null,null,{timeout:8500})
      await click(666,542)
      await click(940,652)
      const pads=parseProject(await download(367,32)).tracks.at(-1).instrument.pads
      assert.equal(pads[36].zone.mode,'loop')
      assert.ok(pads[36].zone.reverse && pads[38].zone.reverse)
      assert.ok(pads[36].zone.end<22000 && pads[36].zone.end>14000)
      for (let i=0;i<2;i++) {
        await page.keyboard.press('Control+z')
        await page.waitForTimeout(350)
      }
      assert.ok((await download(367,32)).equals(clean))
      await click(348,184)
      await command('create sampler from clip')
      await shot('sampler')
      const pitched=parseProject(await download(367,32)).tracks.at(-1).instrument
      assert.equal(pitched.voice,'sampler')
      assert.equal(pitched.sample,pads[36].asset)
      await page.setViewportSize({width:860,height:560})
      await shot('sampler-small')
      assert.deepEqual(errors,[])
      console.log('Sliced, auditioned and edited samples without duplicating PCM')
      return
    }
    if (process.argv.includes('--section')) {
      for (const [mode,tab,markers] of [
        ['section',535,[0,16,48,64,80,112,144]],
        ['insert',645,[64,80,112,144]],
        ['delete',750,[16]]
      ]) {
        await page.mouse.click(669,32,{button:'right'})
        await page.waitForTimeout(400)
        if (mode!=='section') await click(tab,311)
        await shot(mode)
        await click(912,643)
        await shot('changed-'+mode)
        await page.waitForTimeout(330)
        const result = parseProject(await download(367,32))
        assert.deepEqual(result.markers.map(m=>m.beat),markers)
        assert.deepEqual(result.cycle,mode==='section'?{start:64,end:128}:{start:0,end:64})
        if (mode==='insert')
          assert.ok(result.tracks.every(t=>t.clips.every(c=>c.beat>=64)))
        await page.keyboard.press('Control+z')
        await page.waitForTimeout(400)
        assert.ok((await download(367,32)).equals(clean))
      }
      assert.deepEqual(errors,[])
      console.log('Repeated, inserted and deleted time, then restored all sources')
      return
    }
    if (process.argv.includes('--meter')) {
      await page.mouse.click(946,32,{button:'right'})
      await shot('meter-empty')
      await click(903,444)
      await click(805,484)
      await click(903,444)
      await click(658,484)
      await click(903,444)
      await shot('meter')
      await click(890,681)
      await shot('meter-ruler')
      const meters = parseProject(await download(367,32))
      assert.deepEqual(meters.meter_changes,[
        {beat:16,meter:{beats:3,unit:4}},
        {beat:28,meter:{beats:7,unit:8}},
        {beat:42,meter:{beats:4,unit:4}}
      ])
      assert.deepEqual(meters.tracks,parseProject(clean).tracks)
      await page.keyboard.press('Control+z')
      await page.waitForTimeout(300)
      assert.ok((await download(367,32)).equals(clean))
      assert.deepEqual(errors,[])
      console.log('Meter changes kept tracks intact and undid byte for byte')
      return
    }
    if (process.argv.includes('--search')) {
      const search = async text => {
        await page.keyboard.press('Control+/')
        await page.waitForTimeout(500)
        if (text) await page.keyboard.insertText(text)
        await page.waitForTimeout(290)
      }
      const enter = async () => {
        await page.keyboard.press('Enter')
        await page.waitForTimeout(400)
      }
      await search('')
      await shot('search')
      await page.keyboard.insertText('Bassline')
      await page.keyboard.press('ArrowDown')
      await shot('find-clips')
      await enter()
      await shot('find-bass')
      await search('add room reverb')
      await enter()
      await shot('find-reverb')
      assert.equal(parseProject(await download(367,32)).tracks[1].effects.at(-1).kind,'reverb')
      await page.keyboard.press('Control+z')
      await page.waitForTimeout(400)
      assert.ok((await download(367,32)).equals(clean))
      await page.setViewportSize({width:860,height:560})
      await search('track')
      await shot('find-small')
      await page.keyboard.press('Escape')
      await page.waitForTimeout(300)
      await page.keyboard.press('F1')
      await shot('help-small')
      assert.deepEqual(errors,[])
      console.log('Search opened clips and added an undoable device')
      return
    }
    if (process.argv.includes('--monitor')) {
      await click(582,32)
      await page.waitForFunction(()=>window.dawStatus?.playing && window.dawStatus.frame>18000)
      await page.keyboard.press('Shift+m')
      await page.keyboard.press('Shift+d')
      await click(1186,32)
      await shot('monitor')
      const mono=await statsNow()
      assert.equal(mono.stereo,false)
      assert.equal(mono.audible,true)
      await page.keyboard.press('Escape')
      await page.waitForTimeout(300)
      await page.keyboard.press('Shift+u')
      await page.waitForTimeout(500)
      assert.equal((await statsNow()).audible,false)
      assert.ok(await page.evaluate(()=>window.dawStatus.master.some(x=>x>0.001)))
      await page.keyboard.press('Shift+u')
      await page.keyboard.press('Shift+m')
      await page.keyboard.press('Shift+d')
      await page.waitForTimeout(600)
      assert.equal((await statsNow()).stereo,true)
      await click(539,32)
      assert.ok((await download(367,32)).equals(clean))
      assert.deepEqual(errors,[])
      console.log('Verified monitor mono, dim, mute, meter and session isolation')
      return
    }
    if (process.argv.includes('--recovery')) {
      const observe = () => page.evaluate(() => {
        const put = IDBObjectStore.prototype.put
        const now = performance.now.bind(performance)
        window.testClock = window.saves = window.aborts = 0
        performance.now = () => now() + window.testClock
        IDBObjectStore.prototype.put = function(...args) {
          const req = put.apply(this, args)
          if (this.name === 'recovery') {
            this.transaction.addEventListener('complete', () => window.saves++)
            this.transaction.addEventListener('abort', () => window.aborts++)
            if (window.failNext) {
              window.failNext = false
              this.transaction.abort()
            }
          }
          return req
        }
      })
      const tick = () => page.evaluate(() => {window.testClock += 31000})
      const reopen = async expected => {
        await page.reload()
        await page.waitForSelector('#loading', {state:'detached',timeout:15000})
        await page.waitForTimeout(600)
        await click(209,32)
        await shot('recovery-menu')
        await click(243,201)
        await shot('recovered')
        assert.ok(await page.evaluate(() => !window.dispatchEvent(new Event('beforeunload',{cancelable:true}))),
          'recovery must open as unsaved')
        assert.ok((await download(367,32)).equals(expected), 'local copy must be byte-identical after reload')
      }
      await observe()
      await click(78,191)
      await tick()
      await page.waitForTimeout(450)
      assert.equal(await page.evaluate(() => window.saves),0,'requires opt-in')
      await click(1300,32)
      await shot('recovery-settings')
      await click(528,606)
      await click(862,690)
      await page.waitForFunction(()=>window.saves === 1,null,{timeout:5000})
      const first = await download(367,32)
      assert.equal(parseProject(first).tracks[0].mute,true)
      await click(78,252)
      await page.evaluate(()=> { window.failNext = true })
      await tick()
      await page.waitForFunction(()=>window.aborts === 1,null,{timeout:5000})
      await shot('recovery-failed')
      await download(367,32)
      await reopen(first)
      await observe()
      await click(78,252)
      await tick()
      await page.waitForFunction(()=>window.saves === 1,null,{timeout:5000})
      await click(78,313)
      await tick()
      await page.waitForFunction(()=>window.saves === 2,null,{timeout:5000})
      const latest = await download(367,32)
      assert.ok(parseProject(latest).tracks.slice(0,3).every(t=>t.mute))
      await reopen(latest)
      assert.deepEqual(errors,[])
      console.log('Restored exact local snapshots, including after an aborted transaction')
      return
    }
    if (process.argv.includes('--controllers')) {
      await click(225,868)
      await shot('lane-menu')
      await click(276,759)
      await shot('lane')
      await page.mouse.move(308,852)
      await page.mouse.down()
      await page.waitForTimeout(100)
      await page.mouse.move(590,816,{steps:13})
      await page.mouse.move(743,835,{steps:7})
      await page.mouse.move(927,885,{steps:11})
      await page.mouse.move(1180,852,{steps:14})
      await page.waitForTimeout(100)
      await page.mouse.up()
      await shot('bend')
      const edit=parseProject(await download(367,32))
      const points=edit.tracks[2].clips[0].content.controllers
      assert.ok(points.length>32 && points.every(e=>e.controller==='pitch_bend'))
      assert.ok(points.some(e=>e.value>4500) && points.some(e=>e.value<-4500))
      await page.keyboard.press('Control+z')
      await page.waitForTimeout(300)
      assert.ok((await download(367,32)).equals(clean),'undo must restore the whole performance gesture')
      assert.deepEqual(errors,[])
      console.log('Drew and undid',points.length,'pitch bend events')
      return
    }
    if (process.argv.includes('--sidechain')) {
      await click(355,179)
      await page.keyboard.press('v')
      await page.waitForTimeout(300)
      await click(92,711)
      await click(1108,650)
      await shot('detector-menu')
      await click(1086,729)
      const withKey=parseProject(await download(367,32))
      assert.equal(withKey.tracks[0].effects[0].sidechain,withKey.tracks[1].id)
      await page.keyboard.press('Control+z')
      await page.waitForTimeout(300)
      assert.ok((await download(367,32)).equals(clean),'undo must detach the detector')
      assert.deepEqual(errors,[])
      console.log('Selected a compressor sidechain and detached it with undo')
      return
    }
    if (process.argv.includes('--levels')) {
      await click(1357,32)
      await shot('export')
      await click(575,591)
      await page.waitForFunction(()=>window.dawAnalysis, null, {timeout:30000})
      await page.waitForTimeout(330)
      await shot('levels')
      const {levels,progress}=await page.evaluate(()=>({levels:window.dawAnalysis,progress:window.dawProgress}))
      console.log('Offline measurement', levels)
      assert.equal(progress,100)
      assert.ok(levels.rate===48000 && levels.frames>2500000 && levels.integrated_lufs<-5)
      assert.ok(levels.true_peak[0]>=levels.peak[0])
      await click(490,545)
      await shot('match')
      const wav=await download(922,612)
      assert.equal(wav.readUInt16LE(34),24)
      assert.equal(wav.length,44+6*levels.frames)
      let peak=0
      for (let i=44;i<wav.length;i+=6) {
        peak=Math.max(peak,Math.abs(wav.readIntLE(i,3))/8388608)
      }
      const expectedGain=Math.min(-14-levels.integrated_lufs,
        -1-20*Math.log10(Math.max(...levels.true_peak)))
      assert.ok(Math.abs(20*Math.log10(peak/levels.peak[0])-expectedGain)<0.001)
      assert.ok((await download(367,32)).equals(clean),'export gain changed the project')
      await click(1357,32)
      const created=page.waitForEvent('worker',{predicate:w=>w.url().endsWith('offline.js'),timeout:6000})
      await page.mouse.click(575,591)
      const job = await created
      const cancelled=job.waitForEvent('close',{timeout:2500})
      await page.keyboard.press('Escape')
      await cancelled
      await page.waitForTimeout(300)
      assert.ok((await download(367,32)).equals(clean),'cancellation changed the project')
      console.log('Verified WAV gain in dB',expectedGain,'and cancelled a second pass')
      assert.deepEqual(errors,[])
      return
    }
    if (process.argv.includes('--takes')) {
      const drag=async (x,y,to)=>{
        await page.mouse.move(x,y)
        await page.mouse.down()
        await page.waitForTimeout(100)
        await page.mouse.move(to,y,{steps:10})
        await page.waitForTimeout(180)
        await page.mouse.up()
        await page.waitForTimeout(300)
      }
      await drag(401,117,438)
      const {cycle}=parseProject(await download(367,32))
      const length = cycle.end-cycle.start
      assert.ok(length>=1.75 && length<=2.25)
      await click(420,181)
      await page.keyboard.press('Shift+p')
      await page.waitForTimeout(250)
      await click(628,32)
      await shot('take-start')
      await page.waitForFunction(end=>window.dawStatus?.recording && window.dawStatus.record_beat>end,
        cycle.start+3.1*length,{timeout:16000})
      await click(538,32)
      await page.waitForFunction(()=>window.testTracks.every(t=>t.readyState==='ended'),null,{timeout:5000})
      await shot('takes')
      const rec=parseProject(await download(367,32)).tracks[0]
      const passes=rec.takes[0].passes
      assert.ok(passes.length>=4)
      assert.ok(passes.every(c=>c.content.asset===passes[0].content.asset))
      assert.equal(rec.clips.at(-1).take,passes.findLast(c=>c.length===length).id)
      await click(800,724)
      await drag(480,780,1100)
      await shot('comp')
      const result=parseProject(await download(367,32))
      const fragments=result.tracks[0].clips.filter(c=>c.take)
      assert.equal(fragments.length,3)
      assert.equal(fragments.at(-1).take,passes[1].id)
      assert.equal(fragments.at(-1).length,1)
      await click(1079,646)
      await shot('crossfade')
      await click(889,598)
      const blended=parseProject(await download(367,32))
      const pieces=blended.tracks[0].clips.filter(c=>c.take).sort((a,b)=>a.beat-b.beat)
      assert.equal(pieces.length,3)
      assert.deepEqual(pieces[1].fade_curves,['equal_power','equal_power'])
      assert.ok(pieces[1].fades.every(t=>Math.abs(t*60/blended.bpm-0.01)<1e-8))
      await page.keyboard.press('Control+z')
      await page.waitForTimeout(300)
      assert.deepEqual(parseProject(await download(367,32)).tracks[0].clips,result.tracks[0].clips)
      await page.evaluate(()=>window.testSource.close())
      assert.deepEqual(errors,[])
      console.log('Recorded and comped',passes.length,'passes')
      return
    }
    await page.mouse.click(882,31,{button:'right'})
    await page.waitForTimeout(300)
    await click(612,337)
    await click(722,378)
    await click(834,330)
    await shot('tempo')
    await click(890,655)
    const shifted = parseProject(await download(367,32))
    assert.equal(shifted.tempo_changes.length,3)
    assert.ok(shifted.tempo_changes[0].bpm > 112)
    assert.ok(shifted.tempo_changes[1].bpm < 112)
    await page.keyboard.press('Control+z')
    await page.waitForTimeout(300)
    assert.ok((await download(367,32)).equals(clean),'undo must restore all tempo changes and recorded regions')
    if (process.argv.includes('--tempo')) return
    await click(1033,605)
    await click(528,365)
    await click(528,404)
    await shot('tools')
    await click(884,591)
    await shot('scale')
    const keyed=parseProject(await download(367,32))
    assert.deepEqual(keyed.key,{root:0,scale:'major',snap:true})
    await page.keyboard.press('Control+z')
    await page.waitForTimeout(300)
    assert.ok((await download(367,32)).equals(clean),'undo must restore the original scale')
    if (process.argv.includes('--tools')) {
      await page.setViewportSize({width:860,height:560})
      await shot('tools-minimum')
      return
    }
    await page.mouse.click(582,32)
    await page.waitForTimeout(1050)
    await shot('playing')
    const position=await page.evaluate(()=>window.dawStatus)
    assert.ok(position.playing && position.beat>0 && position.record_beat===position.beat,
      'the editor receives the audio worker’s current playhead')
    const stats = await statsNow()
    console.log('Audio output',stats)
    assert.ok(stats.blocks > 8 && stats.peak > 0.02 && stats.peak <= 1 && !stats.bad)
    await page.evaluate(() => {
      const end = performance.now() + 500
      while (performance.now() < end) {}
    })
    const advanced = (await statsNow()).blocks - stats.blocks
    console.log("Audio packets during 500 ms UI stall",advanced)
    assert.ok(advanced>5,"the worker must keep producing audio without the editor")
    await page.keyboard.press('Space')
    await page.mouse.click(178,605)
    await shot('mixer')
    await page.mouse.click(274,605)
    await shot('devices')
    await click(90,710)
    await shot('effect')
    await click(433,692)
    await click(400,220)
    await click(695,170)
    await click(985,218)
    await shot('automation')
    const envelope=parseProject(await download(367,32))
    const curve=envelope.tracks[2].effects[0].automation[0]
    assert.equal(curve.length,3)
    assert.equal(curve[0].beat,8)
    assert.ok(curve[1].value>curve[0].value)
    await page.keyboard.press('a')
    await page.waitForTimeout(300)
    for (let i=0;i<3;i++) {
      await page.keyboard.press('Control+z')
      await page.waitForTimeout(140)
    }
    assert.ok((await download(367,32)).equals(clean),'undo must restore all curve points')
    if (process.argv.includes('--fx')) return
    await page.keyboard.press('Control+g')
    await page.waitForTimeout(300)
    await click(80,729)
    await shot('routing')
    const grouped = parseProject(await download(367,32))
    const bus = grouped.tracks.find(t=>t.instrument.voice==='bus')
    assert.ok(bus && bus.volume_db===0 && bus.output===0)
    assert.equal(grouped.tracks[0].output,bus.id)
    assert.equal(grouped.tracks[2].output,bus.id)
    await click(178,605)
    await shot('mixer-bus')
    await click(52,733)
    await shot('outputs')
    await page.keyboard.press('Escape')
    await page.waitForTimeout(200)
    for (let i=0;i<2;i++) {
      await page.keyboard.press('Control+z')
      await page.waitForTimeout(180)
    }
    assert.ok((await download(367,32)).equals(clean),'undo must restore all routing')
    if (process.argv.includes('--routing')) return
    await page.mouse.click(67,605)
    await page.mouse.click(420,181)
    await shot('audio')
    const initialBytes=await download(367,32)
    const initial=parseProject(initialBytes)
    await click(1180,606)
    await click(545,413)
    await click(776,533)
    await shot('stretch')
    await click(890,618)
    const processed=parseProject(await download(367,32))
    const resized=processed.tracks[0].clips[0]
    const first=initial.tracks[0].clips[0]
    assert.equal(resized.id,first.id)
    assert.ok(Math.abs(resized.length-first.length/2)<0.001)
    assert.notEqual(resized.content.asset,first.content.asset)
    assert.ok(processed.assets[first.content.asset].pcm.equals(initial.assets[first.content.asset].pcm))
    const result=processed.assets[resized.content.asset]
    assert.equal(result.pcm.length/8,Math.round(resized.length*60/processed.bpm*result.rate))
    console.log("Stretched clip and retained original", {frames:result.pcm.length/8})
    await page.keyboard.press('Control+z')
    await page.waitForTimeout(300)
    assert.ok((await download(367,32)).equals(initialBytes),'undo must fully restore the original source')
    await page.waitForTimeout(300)
    await page.keyboard.press('Control+b')
    await shot('media')
    await page.mouse.click(469,348,{delay:90})
    await page.waitForFunction(()=>window.dawStatus?.preview?.[1]>2000,null,{timeout:5000})
    await shot('preview')
    await page.keyboard.press('Escape')
    await page.waitForFunction(()=>window.dawStatus?.preview===null,null,{timeout:5000})
    await page.waitForTimeout(300)
    await page.mouse.click(1357,32)
    await shot('export')
    if (process.argv.includes('--dialogs')) {
      await page.mouse.click(845,362,{delay:90})
      await shot('export-midi')
      return
    }
    await page.keyboard.press('Escape')
    await page.waitForTimeout(300)
    await page.mouse.click(209,32)
    await shot('project')
    await page.keyboard.press('Escape')
    await page.waitForTimeout(300)
    await page.mouse.click(226,86)
    await shot('tracks')
    await page.keyboard.press('Escape')
    await page.waitForTimeout(250)
    await page.mouse.click(360,294)
    await page.keyboard.press('Home')
    await page.setViewportSize({width:1024,height:690})
    await shot('small')
    await page.setViewportSize({width:860,height:560})
    await shot('minimum')
    await page.setViewportSize({width:1440,height:920})
    await page.waitForTimeout(300)
    const original=parseProject(await download(367,32))
    assert.equal(await page.evaluate(()=>window.testTracks.length),0)
    await click(400,294)
    await click(627,32)
    await capture()
    await page.keyboard.down('a')
    const noteStart = await page.evaluate(()=>window.dawStatus.frame)
    await shot('record-midi')
    await page.waitForFunction(start=>window.dawStatus.frame >= start+5500,noteStart,{timeout:6000})
    await page.keyboard.up('a')
    await click(538,32)
    await page.keyboard.press('Escape')
    await page.waitForTimeout(220)
    await shot('after-midi')
    const withNotes=parseProject(await download(367,32))
    assert.equal(withNotes.tracks[2].clips.length,original.tracks[2].clips.length+1)
    const take=withNotes.tracks[2].clips.at(-1)
    assert.equal(take.content.notes[0].key,60)
    assert.ok(take.content.notes[0].length>0.1)
    assert.equal(await page.evaluate(()=>window.testTracks.length),0)
    await click(126,314) // disarm MIDI
    await click(500,32)
    await click(420,181)
    await click(627,32)
    await shot("mic-start")
    console.log("Microphone state",await page.evaluate(()=>window.testTracks.map(t=>t.readyState)))
    await page.waitForFunction(()=>window.testTracks.some(t=>t.readyState==='live'),null,{timeout:5000})
    await capture()
    await shot('record-audio')
    await click(538,32)
    await page.waitForFunction(()=>window.testTracks.every(t=>t.readyState==='ended'),null,{timeout:5000})
    await page.evaluate(()=>window.testSource.close())
    const saved=await download(367,32)
    const withAudio=parseProject(saved)
    assert.equal(withAudio.tracks[0].clips.length,original.tracks[0].clips.length+1)
    const {pcm}=withAudio.assets[withAudio.tracks[0].clips.at(-1).content.asset]
    assert.ok(pcm.length>8*4096)
    let peak=0
    for (let i=0;i<pcm.length;i+=4) peak=Math.max(peak,Math.abs(pcm.readFloatLE(i)))
    assert.ok(peak>0.001 && peak<=1)
    console.log('Recorded MIDI and simulated microphone', {frames:pcm.length/8,peak})
    await click(209,32)
    await click(221,76)
    await shot('empty')
    await click(209,32)
    const [chooser]=await Promise.all([page.waitForEvent('filechooser',{timeout:5000}),click(221,107)])
    await chooser.setFiles({ name:'Verified.now', mimeType:'application/octet-stream', buffer:saved })
    await page.waitForTimeout(600)
    const reopened=await download(367,32)
    assert.ok(saved.equals(reopened),'project must round-trip losslessly')
    await click(1357,32)
    const wav=await download(880,591)
    assert.equal(wav.subarray(0,4).toString(),'RIFF')
    assert.equal(wav.readUInt32LE(24),48000)
    assert.equal(wav.readUInt16LE(34),24)
    assert.equal(wav.readUInt32LE(40),wav.length-44)
    await click(1357,32)
    await click(845,362)
    await shot('export-midi')
    const midi=await download(881,528)
    assert.equal(midi.subarray(0,4).toString(),'MThd')
    assert.ok(midi.length>100)
    await click(226,86)
    await click(275,158)
    await shot('pads')
    await click(343,870)
    await click(289,668)
    await click(583,698)
    await page.mouse.move(288,787)
    await page.mouse.down()
    await page.mouse.move(805,787,{steps:10})
    await page.mouse.up()
    await shot('drum-grid')
    const grid=parseProject(await download(367,32))
    const kit=grid.tracks.at(-1)
    assert.equal(kit.instrument.voice,'drums')
    assert.ok(kit.clips[0].content.notes.length>=9)
    assert.ok(!(await statsNow()).bad)
    assert.deepEqual(errors,[])
    console.log('Web smoke check passed')
  } catch (error) {
    if (page && !page.isClosed()) {
      await page.screenshot({path:path.join(dest,'failure.png'),timeout:5000})
        .catch(e=>console.warn('Could not capture browser failure',e.message))
    }
    throw error
  } finally { await browser.close() }
}
run().catch(e => { console.error(e); process.exitCode = 1 }).finally(() => server.close())

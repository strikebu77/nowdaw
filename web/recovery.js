// The UI owns one optional local .now snapshot. Audio workers never open
// IndexedDB. A write succeeds only when the transaction has committed.
let exists = false, status = 0, message = '', bytes
let sources = new Map(), pending, header

function useStore(mode, action) {
  return new Promise((resolve, reject) => {
    const open = indexedDB.open('nowdaw.studio', 1)
    open.onupgradeneeded = () => open.result.createObjectStore('recovery')
    open.onerror = () => reject(open.error)
    open.onsuccess = () => {
      const db = open.result
      try {
        const tx = db.transaction('recovery', mode)
        const request = action(tx.objectStore('recovery'))
        tx.oncomplete = () => resolve(request.result)
        tx.onabort = () => reject(tx.error || new Error('Storage unavailable'))
      } catch (e) { reject(e) }
      finally { db.close() }
    }
  })
}
function fail(error) {
  message = error?.message || String(error)
  status = -1
}
export async function probeRecovery() {
  try {
    if (await useStore('readonly', s => s.getKey('latest'))) exists = true
  } catch { /* Storage is optional. Report write errors after opt-in. */ }
}
export function hasRecovery() { return exists }
export function recoveryStatus() { return status }
export function recoveryError() { return message }
export function beginRecovery(prefix) {
  header = new Blob([prefix])
  pending = new Map()
}
export function recoverySource(id, size, pcm) {
  const blob = pcm.length ? new Blob([size, pcm]) : sources.get(id)
  if (!blob) throw Error('Missing local source')
  pending.set(id, blob)
}
export function commitRecovery() {
  const copy = new Blob([header, ...pending.values()])
  sources = pending
  pending = header = undefined
  status = 0
  useStore('readwrite', s => s.put(copy, 'latest')).then(() => {
    exists = true
    status = 1
  }, fail)
}
export function releaseRecovery() {
  sources.clear()
  pending = header = undefined
}
export async function readRecovery() {
  status = 0
  try {
    const file = await useStore('readonly', s => s.get('latest'))
    if (!file) {
      exists = false
      throw Error('No local autosave found')
    }
    if (!(file instanceof Blob) || file.size > 900000000) throw Error('Invalid recovery file')
    bytes = new Uint8Array(await file.arrayBuffer())
    status = 1
  } catch (e) { fail(e) }
}
export function recoveryData() {
  const data = bytes
  bytes = undefined
  return data
}

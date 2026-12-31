import FileViewer from '@/components/FileViewer.vue'
import { ApiError } from './api'
import { openDialog } from './ask'
import { session } from './session'

const forApp = new Map<string, { blob: Blob; name: string }>()
const app = window as any
/** The address of a file that this page made. The Android app cannot read it, so the app asks with tapkvmFile (D185). */
export function fileUrl(content: Blob, name: string): string {
  const url = URL.createObjectURL(content)
  if (app.tapkvmFiles) forApp.set(url, { blob: content, name })
  return url
}
export function dropFile(url: string) { URL.revokeObjectURL(url); forApp.delete(url) }
app.tapkvmFile = (url: string): boolean => {
  const f = forApp.get(url)
  if (!f) return false
  const r = new FileReader()
  r.onload = () => app.tapkvmFiles.save(f.name, String(r.result).split(',')[1] || '')
  r.readAsDataURL(f.blob)
  return true
}
/** Saves `content` as a file on the device of the person. */
export function saveFile(content: Blob, name: string) {
  const href = fileUrl(content, name)
  Object.assign(document.createElement('a'), { href, download: name }).click()
  setTimeout(() => dropFile(href), 5000)
}

/** `progress` gets 0 to 100. */
export function upload(url: string, file: Blob, progress: (percent: number) => void, headers: Record<string, string> = {}): Promise<any> {
  return new Promise((resolve, reject) => {
    const x = new XMLHttpRequest()
    x.open('POST', url)
    for (const [k, v] of Object.entries({ 'X-CSRF-Token': session.csrf, 'Content-Type': 'application/octet-stream', ...headers })) x.setRequestHeader(k, v)
    x.upload.onprogress = (e) => { if (e.lengthComputable) progress((e.loaded / e.total) * 100) }
    x.onload = () => {
      let d: any = null
      try { d = JSON.parse(x.responseText) } catch { /* not JSON */ }
      if (x.status >= 200 && x.status < 300) resolve(d)
      else reject(new ApiError(d?.error || `${x.status} ${x.statusText}`, x.status, d))
    }
    x.onerror = () => reject(new ApiError('The upload was interrupted', 0))
    x.send(file)
  })
}
export const viewFile = (f: { title: string; url: string; name: string; size: number }) => openDialog(FileViewer, f).catch(() => {})

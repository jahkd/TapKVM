<script setup lang="ts">
import '@xterm/xterm/css/xterm.css'
import { FitAddon } from '@xterm/addon-fit'
import { Terminal } from '@xterm/xterm'
import { onBeforeUnmount, onMounted, shallowRef, useTemplateRef } from 'vue'
import type { ConsoleKind } from '@/lib/terminal'
import ModalDialog from './ModalDialog.vue'

const { kind, token, run = '', as = '' } = defineProps<{ kind: ConsoleKind; token: string; run?: string; as?: string }>()
const emit = defineEmits<{ close: [] }>()
const box = useTemplateRef<HTMLElement>('box')
const hint = shallowRef(false)
const term = new Terminal({ cursorBlink: true, fontSize: 14, scrollback: 5000, convertEol: false })
const fit = new FitAddon()
const enc = new TextEncoder()
let ws: WebSocket | undefined
let watcher: ResizeObserver | undefined
const send = (v: unknown) => { if (ws?.readyState === 1) ws.send(v instanceof Uint8Array ? v as Uint8Array<ArrayBuffer> : JSON.stringify(v)) }
const sendBreak = () => { send({ break: true }); term.focus() }

onMounted(() => {
  term.loadAddon(fit)
  term.open(box.value!)
  fit.fit()
  ws = new WebSocket(`${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}/api/${kind}/ws`)
  ws.binaryType = 'arraybuffer'
  ws.onopen = () => { send({ token, resize: [term.cols, term.rows], ...(as ? { user: as } : {}) }); term.focus() }
  let pending = run ? `${run}\r` : ''
  ws.onmessage = (m) => {
    if (typeof m.data === 'string') {
      const why = JSON.parse(m.data).closed
      if (why) term.write(`\r\n\x1b[33m[terminal closed: ${why}]\x1b[0m\r\n`)
      return
    }
    // The first output says that the shell is ready. The person sees the command and can stop it.
    if (pending) { const p = pending; pending = ''; setTimeout(() => send(enc.encode(p)), 300) }
    term.write(new Uint8Array(m.data))
  }
  ws.onclose = () => term.write('\r\n\x1b[2m[disconnected]\x1b[0m\r\n')
  term.onData((d) => send(enc.encode(d)))
  watcher = new ResizeObserver(() => { fit.fit(); send({ resize: [term.cols, term.rows] }) })
  watcher.observe(box.value!)
})
onBeforeUnmount(() => {
  watcher?.disconnect()
  if (ws) { ws.onclose = null; ws.close() }
  term.dispose()
})
</script>

<template>
  <ModalDialog v-slot="{ close }" class="term-dlg" aria-labelledby="term-title" @close="emit('close')">
    <div class="row mb-2">
      <h2 id="term-title" class="!m-0">{{ kind === 'console' ? 'Serial console' : 'Terminal' }}</h2>
      <template v-if="kind === 'console'">
        <button id="term-break" class="btn btn-sm" type="button" @click="sendBreak">Send break</button>
        <button type="button" class="hint-btn" :aria-expanded="hint" aria-label="More about this" @click="hint = !hint">?</button>
        <div v-if="hint" class="hint-detail">Sends a serial BREAK: SysRq on Linux, the boot monitor on some machines.</div>
      </template>
      <span class="muted small">Ctrl+Shift+C / Ctrl+Shift+V copy and paste in most browsers</span><span class="flex-1" />
      <button class="btn btn-sm" type="button" @click="close">Close</button>
    </div>
    <div ref="box" class="term-box" />
  </ModalDialog>
</template>

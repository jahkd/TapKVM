<script setup lang="ts">
import { reactive, watch } from 'vue'
import PageForm from '@/components/PageForm.vue'
import { api, post } from '@/lib/api'
import { confirmDialog, toast } from '@/lib/dialogs'
import { NUMBER } from '@/lib/field'
import { useLoad } from '@/lib/load'
import { portClash } from '@/lib/ports'
import { can } from '@/lib/session'

const now = useLoad(async () => {
  const [cipher, plain] = await Promise.all([api('/api/tls/ciphers'), api('/api/stream/plain')])
  return { cipher, plain }
}, { perm: 'settings.view' })
const form = reactive({ order: 'auto', plain: false, port: '' as number | '' })
watch(now.data, (v) => { if (v) Object.assign(form, { order: v.cipher.order, plain: v.plain.enabled, port: v.plain.port }) })
async function save(el: HTMLFormElement) {
  const was = now.data.value!
  const port = Number(form.port)
  if (form.plain && await portClash(el, 'enc-port', 'video', port)) return
  if (form.plain && !was.plain.enabled && !(await confirmDialog('Send video unencrypted on the local network? Anyone on the network could watch it. This shows as a failed security check.', { title: 'Send video unencrypted', action: 'Turn on', danger: true, check: true }))) return
  if (form.order !== was.cipher.order) await post('/api/tls/ciphers', { order: form.order })
  if (form.plain !== was.plain.enabled || port !== was.plain.port) await post('/api/stream/plain', { enabled: form.plain, port })
  toast('Encryption settings saved')
  await now.load()
}
</script>

<template>
  <div class="card" data-section="encryption">
    <h2>Stream encryption</h2>
    <PageForm id="enc-form" :submit="save">
      <label class="label" for="enc-order">Preferred cipher</label>
      <select id="enc-order" v-model="form.order" class="field w-full"><option value="auto">Automatic (ChaCha20 on boards without AES hardware)</option><option value="chacha">ChaCha20 first (fastest without AES hardware)</option><option value="aes">AES-GCM first (fastest with AES hardware)</option></select>
      <p v-if="now.data.value" id="enc-active" class="muted small mt-1">Now: {{ now.data.value.cipher.active }}. This board {{ now.data.value.cipher.aes_hardware ? 'has' : 'has no' }} AES hardware.</p>
      <div class="mt-3 flex items-start gap-2"><input id="enc-plain" v-model="form.plain" type="checkbox" class="mt-1" aria-describedby="enc-help"><div><label for="enc-plain"><b>Unencrypted video on the local network</b></label><br><span id="enc-help" class="muted small">Only for boards too slow to encrypt. Apps on your home network then get the picture without encryption on port <input id="enc-port" v-model="form.port" class="field inline w-20 py-0" name="enc-port" aria-label="Port of the unencrypted video" min="1024" max="65535" data-setting="stream.plain_port" v-bind="NUMBER">. Anyone on the network could watch it. Sign-in and remote control stay encrypted, and the browser preview is always encrypted. Shows as a failed security check while on.</span></div></div>
      <p v-if="can('security.manage')" class="mt-3"><button class="btn btn-primary" type="submit" :disabled="!now.data.value">Save</button></p>
    </PageForm>
  </div>
</template>

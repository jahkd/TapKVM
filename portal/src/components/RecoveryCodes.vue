<script setup lang="ts">
import { onScopeDispose, shallowRef } from 'vue'
import { dropFile, fileUrl } from '@/lib/files'
import { session } from '@/lib/session'
import { status } from '@/lib/status'
import ModalDialog from './ModalDialog.vue'

/** The codes show one time. The box keeps only their hashes, so the browser makes the file. */
const { codes } = defineProps<{ codes: string[] }>()
const emit = defineEmits<{ close: [] }>()
const host = location.hostname
const text = [
  'TapKVM recovery codes',
  `Box: ${status.value?.server?.name || host} (${host})`,
  `Account: ${session.user}`,
  `Created: ${new Date().toISOString().slice(0, 16).replace('T', ' ')} UTC`,
  '',
  'Each code works ONCE in place of an authenticator code (sign-in and elevation).',
  'Making new codes (Settings > Security > New recovery codes) cancels these.',
  'Keep this file private: in a password manager, or printed and stored safely.',
  '', ...codes, '',
].join('\n')
const name = `tapkvm-recovery-codes-${(session.user || 'user').replace(/[^\w.-]/g, '_')}-${host.replace(/[^A-Za-z0-9.-]/g, '_')}.txt`
const href = fileUrl(new Blob([text], { type: 'text/plain' }), name)
onScopeDispose(() => dropFile(href))
const note = shallowRef('')
async function copy() {
  try { await navigator.clipboard.writeText(text); note.value = 'Copied.' } catch { note.value = 'Copy is blocked here: use Download, or select the codes.' }
}
</script>

<template>
  <ModalDialog v-slot="{ close }" @close="emit('close')">
    <h2>Recovery codes</h2>
    <p class="muted">Each code works once instead of an authenticator code. Store them somewhere safe (password manager, printed). They are not shown again.</p>
    <pre class="secret mt-2">{{ codes.join('\n') }}</pre>
    <div class="row mt-3"><a id="rc-download" class="btn btn-primary" :href="href" :download="name">Download (.txt)</a><button id="rc-copy" class="btn" type="button" @click="copy">Copy</button><span class="small muted" role="status">{{ note }}</span><span class="flex-1" /><button class="btn" type="button" @click="close">Close</button></div>
  </ModalDialog>
</template>

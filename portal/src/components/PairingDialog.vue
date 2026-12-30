<script setup lang="ts">
import { computed } from 'vue'
import CopyText from './CopyText.vue'
import ModalDialog from './ModalDialog.vue'
import QrCode from './QrCode.vue'

/** The sign-in data of a new client (`client`), a pairing code (`pairing`), or both. */
const { client, pairing } = defineProps<{ client?: { username: string; password: string }; pairing?: { code: string; expires: number; uri?: string; qr_svg: string } }>()
const emit = defineEmits<{ close: [] }>()
const host = location.host
const until = computed(() => new Date((pairing?.expires ?? 0) * 1000).toLocaleTimeString())
</script>

<template>
  <ModalDialog v-slot="{ close }" @close="emit('close')">
    <template v-if="client">
      <h2>Client "{{ client.username }}" created</h2>
      <p>Sign in on the app with:</p>
      <dl class="kv"><dt>Server</dt><dd class="mono">{{ host }}</dd><dt>Username</dt><dd class="secret">{{ client.username }}</dd><dt>Password</dt><dd class="secret">{{ client.password }}</dd></dl>
      <p class="muted small mt-2">The password is shown only once. Reset it later from the Users table.</p>
    </template>
    <template v-if="pairing">
      <component :is="client ? 'h3' : 'h2'">{{ client ? 'Or pair with a code' : 'Pair with a code' }}</component>
      <div class="row gap-5"><QrCode :svg="pairing.qr_svg" label="QR code for pairing" /><div><div class="pair-code">{{ pairing.code }}</div><p class="muted">Valid until {{ until }}. Single use.</p></div></div>
      <template v-if="pairing.uri"><p class="label">Pairing link (for the desktop client: paste it in Add by address)</p><CopyText :text="pairing.uri" /></template>
    </template>
    <div class="row mt-4 justify-end"><button class="btn" type="button" @click="close">Close</button></div>
  </ModalDialog>
</template>

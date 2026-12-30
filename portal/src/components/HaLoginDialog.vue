<script setup lang="ts">
import ModalDialog from './ModalDialog.vue'
import QrCode from './QrCode.vue'

/** A new camera login: the password shows one time. */
defineProps<{ login: any }>()
const emit = defineEmits<{ close: [] }>()
</script>

<template>
  <ModalDialog v-slot="{ close }" @close="emit('close')">
    <h2>Login created</h2>
    <p>Copy these now: the password is not shown again.</p>
    <p class="mt-2">User name: <code>{{ login.username }}</code><br>Password: <code>{{ login.password }}</code></p>
    <h3>In Home Assistant</h3>
    <ol class="small ml-5 list-decimal">
      <li>Settings → Devices &amp; services → <b>Add integration</b> → <b>Generic Camera</b>.</li>
      <li>Stream source URL: <code>{{ login.rtsp_url }}</code></li>
      <li>Leave the still image URL empty. RTSP transport <b>TCP</b>, authentication <b>digest</b>, then the user name and password above.</li>
    </ol>
    <h3>On a phone or tablet (VLC, Home Assistant app…)</h3>
    <div class="row gap-5"><QrCode :svg="login.qr_svg" label="QR code with the full stream address" /><div class="small">Scan with the phone's camera to copy the full address (login included), then in <b>VLC</b>: Network stream / Open network stream → paste.<br>Address: <code class="break-all">{{ login.rtsp_url_with_login }}</code><br><span class="muted">Treat this QR code like a password. Works on the home network or VPN.</span></div></div>
    <p v-if="!login.rtsp_enabled" class="mt-2"><span class="chip warn">The camera stream is still off: tick "Offer the camera stream" and save.</span></p>
    <div class="row mt-4 justify-end"><button class="btn" type="button" @click="close">Close</button></div>
  </ModalDialog>
</template>

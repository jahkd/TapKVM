<script setup lang="ts">
import ModalDialog from './ModalDialog.vue'

defineProps<{ title: string; results: { channel: string; ok: boolean; error?: string }[] }>()
const emit = defineEmits<{ close: [] }>()
</script>

<template>
  <ModalDialog v-slot="{ close }" @close="emit('close')">
    <h2>{{ title }}</h2>
    <p v-for="x in results" :key="x.channel"><span class="chip" :class="x.ok ? 'ok' : 'err'">{{ x.channel }}</span> {{ x.ok ? 'delivered' : x.error }}</p>
    <div class="row mt-4 justify-end"><button class="btn" type="button" @click="close">Close</button></div>
  </ModalDialog>
</template>

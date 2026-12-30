<script setup lang="ts">
import ModalDialog from './ModalDialog.vue'

/** Shows a result, often a secret that the box shows one time only. */
defineProps<{ title: string; text?: string; secret?: string; after?: string; file?: { href: string; name: string; label: string }; more?: [string, string][] }>()
const emit = defineEmits<{ close: [] }>()
</script>

<template>
  <ModalDialog v-slot="{ close }" @close="emit('close')">
    <h2>{{ title }}</h2>
    <p v-if="text" class="muted">{{ text }}</p>
    <p v-if="file" class="mt-2"><a class="btn btn-primary" :href="file.href" :download="file.name">{{ file.label }}</a></p>
    <p v-if="secret" class="secret mt-2">{{ secret }}</p>
    <template v-for="[name, value] in more" :key="name"><p class="label">{{ name }}</p><div class="secret small">{{ value }}</div></template>
    <p v-if="after" class="muted small mt-2">{{ after }}</p>
    <div class="row mt-4 justify-end"><button class="btn" type="button" @click="close">Close</button></div>
  </ModalDialog>
</template>

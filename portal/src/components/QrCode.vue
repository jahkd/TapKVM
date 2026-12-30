<script setup lang="ts">
import { computed } from 'vue'

/** A QR code that the box drew. As a picture, it cannot run anything in the page. */
const { svg, label } = defineProps<{ svg: string; label: string }>()
const src = computed(() => `data:image/svg+xml,${encodeURIComponent(svg)}`)
</script>

<template>
  <div class="qr"><img :src="src" :alt="label"></div>
</template>

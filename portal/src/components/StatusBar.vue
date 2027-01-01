<script setup lang="ts">
import { computed } from 'vue'
import type { Status } from '@/lib/soc2'

/** How many checks are OK, as one bar with a part for each status. The text next to it has the numbers. */
const { counts } = defineProps<{ counts: Record<Status, number> }>()
const PARTS: [Status, string][] = [['pass', 'fill-emerald-500'], ['warn', 'fill-amber-500'], ['fail', 'fill-red-500'], ['unknown', 'fill-neutral-400']]
const parts = computed(() => {
  const total = PARTS.reduce((n, [s]) => n + counts[s], 0) || 1
  let x = 0
  return PARTS.filter(([s]) => counts[s]).map(([s, look]) => { const w = counts[s] / total * 100, at = x; x += w; return { s, look, w, x: at } })
})
</script>

<template>
  <svg class="block h-2 w-full overflow-hidden rounded-full bg-neutral-200 dark:bg-neutral-800" viewBox="0 0 100 4" preserveAspectRatio="none" aria-hidden="true">
    <rect v-for="p in parts" :key="p.s" :class="p.look" :x="p.x" y="0" :width="p.w" height="4" />
  </svg>
</template>

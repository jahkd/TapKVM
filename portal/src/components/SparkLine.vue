<script setup lang="ts">
import { computed } from 'vue'
import { sparkPoints } from '@/lib/pure.js'

/** One filled line, and a second line without a fill. `slots`: the number of places from left to right. */
const { values, second, max, slots, label } = defineProps<{ values: (number | null)[]; second?: (number | null)[]; max: number; slots: number; label: string }>()
const W = 300, H = 56
const points = computed(() => sparkPoints(values, W, H, max, slots))
const first = computed(() => points.value.split(' ')[0]?.split(',')[0] || W)
</script>

<template>
  <svg class="spark" :viewBox="`0 0 ${W} ${H}`" preserveAspectRatio="none" role="img" :aria-label="label">
    <line x1="0" :y1="H - 0.5" :x2="W" :y2="H - 0.5" />
    <template v-if="points"><polygon :points="`${first},${H} ${points} ${W},${H}`" /><polyline :points="points" /></template>
    <polyline v-if="second" class="tx" :points="sparkPoints(second, W, H, max, slots)" />
  </svg>
</template>

<script setup lang="ts">
const { percent } = defineProps<{ percent: number }>()
</script>

<template>
  <svg class="meter" :class="{ err: percent >= 90, warn: percent >= 75 && percent < 90 }" viewBox="0 0 100 4" preserveAspectRatio="none" aria-hidden="true"><rect :width="percent.toFixed(1)" height="4" /></svg>
</template>

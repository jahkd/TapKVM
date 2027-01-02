<script setup lang="ts">
import { computed } from 'vue'

const { rows } = defineProps<{ rows: [string, unknown][] }>()
const shown = computed(() => rows.filter(([, v]) => v !== undefined && v !== null && v !== '' && v !== false))
</script>

<template>
  <dl class="kv"><template v-for="[k, v] in shown" :key="k"><dt>{{ k }}</dt><dd>{{ v }}</dd></template></dl>
</template>

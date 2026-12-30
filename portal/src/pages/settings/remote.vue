<script setup lang="ts">
import ConsoleCard from '@/cards/ConsoleCard.vue'
import KvmCard from '@/cards/KvmCard.vue'
import MediaCard from '@/cards/MediaCard.vue'
import PowerCard from '@/cards/PowerCard.vue'
import { shallowRef } from 'vue'

/** The power answer also brings the serial pins of the board. */
const serialPins = shallowRef()
</script>

<template>
  <div v-balance class="grid-forms"><ConsoleCard /><PowerCard @board="serialPins = $event" /><MediaCard /><KvmCard :serial-pins="serialPins" /></div>
</template>

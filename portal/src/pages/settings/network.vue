<script setup lang="ts">
import { useTemplateRef } from 'vue'
import FirewallCard from '@/cards/FirewallCard.vue'
import HotspotCard from '@/cards/HotspotCard.vue'
import RadioCard from '@/cards/RadioCard.vue'
import TunnelCard from '@/cards/TunnelCard.vue'
import WifiCard from '@/cards/WifiCard.vue'
import { useWifi } from '@/lib/wifi'

const wifi = useWifi()
const tunnel = useTemplateRef('tunnel')
</script>

<template>
  <div v-balance class="grid-forms"><WifiCard :wifi="wifi" /><FirewallCard @changed="tunnel?.load()" /><TunnelCard ref="tunnel" /><RadioCard :wifi="wifi" /><HotspotCard :wifi="wifi" /></div>
</template>

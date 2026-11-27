<script setup lang="ts">
defineProps<{ animated?: boolean }>()
</script>

<template>
  <svg viewBox="0 0 64 64" fill="none" aria-hidden="true" :class="{ 'brand-animated': animated }">
    <defs>
      <linearGradient id="brand-surface" x1="5" y1="2" x2="58" y2="64" gradientUnits="userSpaceOnUse"><stop stop-color="#243D4A"/><stop offset="1" stop-color="#0D1D2D"/></linearGradient>
      <linearGradient id="brand-link" x1="14" y1="14" x2="50" y2="51" gradientUnits="userSpaceOnUse"><stop stop-color="#B3F5E5"/><stop offset=".48" stop-color="#59E2C5"/><stop offset="1" stop-color="#55AEEB"/></linearGradient>
    </defs>
    <rect x="1" y="1" width="62" height="62" rx="18" fill="url(#brand-surface)"/>
    <rect x="1.5" y="1.5" width="61" height="61" rx="17.5" stroke="white" stroke-opacity=".12"/>
    <g stroke="url(#brand-link)" stroke-width="4.7" stroke-linecap="round" stroke-linejoin="round">
      <path class="brand-path first" d="M18 34V27a10 10 0 0 1 10-10h17m-6-6 6 6-6 6"/>
      <path class="brand-path second" d="M46 30v7a10 10 0 0 1-10 10H19m6 6-6-6 6-6"/>
      <path class="brand-bridge" d="m26 36 12-8"/>
    </g>
  </svg>
</template>

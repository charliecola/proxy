<script setup lang="ts">
import BrandMark from './BrandMark.vue'

defineProps<{ ready: boolean }>()
const emit = defineEmits<{ complete: [] }>()
</script>

<template>
  <div class="launch-screen" role="status" :aria-label="ready ? '代理已就绪' : '正在启动代理'" @animationend.self="emit('complete')">
    <div class="launch-light" aria-hidden="true"/>
    <div class="launch-content" aria-hidden="true">
      <div class="launch-emblem">
        <span class="launch-outline"/>
        <div class="launch-badge">
          <BrandMark animated class="launch-mark"/>
          <span class="launch-sheen"/>
        </div>
      </div>
      <div class="launch-wordmark">代理</div>
    </div>
  </div>
</template>

<style scoped>
@property --launch-aperture {
  syntax: '<length>';
  inherits: false;
  initial-value: 0px;
}
.launch-screen { position: fixed; inset: 0; z-index: 200; display: grid; place-items: center; background: var(--canvas); overflow: hidden; animation: launch-lifetime 1.2s linear both; }
.launch-screen.startup-leave-active { animation: launch-uncover .65s cubic-bezier(.65,0,.35,1) both; mask-image: radial-gradient(circle at 50% calc(50% - 20px),transparent calc(var(--launch-aperture) - 1px),#000 var(--launch-aperture)); pointer-events: none; }
.launch-content { position: relative; width: 84px; height: 84px; transform: translateY(-20px); transition: opacity .16s ease,transform .3s ease; }
.startup-leave-to .launch-content { opacity: 0; transform: translateY(-24px) scale(.98); }
.launch-light { position: absolute; width: min(440px,80vw); aspect-ratio: 1; margin-top: -40px; border-radius: 50%; pointer-events: none; background: radial-gradient(ellipse at 43% 42%,color-mix(in srgb,var(--primary) 9%,transparent),transparent 60%),radial-gradient(ellipse at 65% 60%,#64aeeb0a,transparent 65%); animation: launch-light-in .9s ease-out both; }
.launch-emblem { position: relative; width: 100%; height: 100%; animation: launch-emblem-in .72s cubic-bezier(.16,1,.3,1) both; }
.launch-outline { position: absolute; inset: -8px; border: 1px solid color-mix(in srgb,var(--primary) 22%,transparent); border-radius: 29px; animation: launch-outline-out .95s cubic-bezier(.2,.7,.2,1) .12s both; }
.launch-badge { position: relative; width: 100%; height: 100%; border-radius: 24px; overflow: hidden; isolation: isolate; box-shadow: 0 14px 28px -10px #102e3833,0 3px 8px #102e3810; }
.launch-mark { display: block; width: 100%; height: 100%; }
.launch-mark :deep(.brand-path) { stroke-dasharray: 80; stroke-dashoffset: 80; animation: launch-arrow-in .58s cubic-bezier(.3,.6,.2,1) .16s both; }
.launch-mark :deep(.brand-path.second) { animation-delay: .28s; }
.launch-mark :deep(.brand-bridge) { opacity: 0; animation: launch-bridge-in .3s ease .57s both; }
.launch-sheen { position: absolute; inset: -60%; z-index: 1; pointer-events: none; background: linear-gradient(110deg,transparent 39%,#ffffff00 44%,#ffffff20 50%,#ffffff00 56%,transparent 61%); animation: launch-sheen-pass .8s cubic-bezier(.2,.5,.2,1) .35s both; }
.launch-wordmark { position: absolute; top: calc(100% + 24px); left: 50%; font-size: 24px; font-weight: 600; line-height: 1.4; letter-spacing: 5px; padding-left: 5px; white-space: nowrap; color: var(--ink); animation: launch-wordmark-in .5s cubic-bezier(.2,.7,.2,1) .22s both; }
@keyframes launch-lifetime { from,to { opacity: 1; } }
@keyframes launch-uncover { from { --launch-aperture: 0px; } to { --launch-aperture: 100vmax; } }
@keyframes launch-light-in { from { opacity: 0; transform: scale(.85); } to { opacity: 1; transform: scale(1); } }
@keyframes launch-emblem-in { from { opacity: 0; transform: translateY(12px) scale(.86); } to { opacity: 1; transform: translateY(0) scale(1); } }
@keyframes launch-outline-out { 0% { opacity: 0; transform: scale(.88); } 35% { opacity: .7; } 100% { opacity: 0; transform: scale(1.13); } }
@keyframes launch-arrow-in { to { stroke-dashoffset: 0; } }
@keyframes launch-bridge-in { from { opacity: 0; } to { opacity: 1; } }
@keyframes launch-sheen-pass { from { transform: translateX(-75%); } to { transform: translateX(75%); } }
@keyframes launch-wordmark-in { from { opacity: 0; transform: translate(-50%,6px); } to { opacity: 1; transform: translate(-50%,0); } }
@media (prefers-reduced-motion: reduce) {
  .launch-screen, .launch-screen *, .launch-mark :deep(*) { animation-duration: .001ms !important; animation-delay: 0ms !important; animation-iteration-count: 1 !important; transition-duration: .001ms !important; }
  .launch-outline, .launch-sheen { display: none; }
  .launch-mark :deep(.brand-path) { stroke-dashoffset: 0; }
  .launch-mark :deep(.brand-bridge) { opacity: 1; }
}
</style>

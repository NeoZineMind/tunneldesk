<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, watch } from 'vue'
import { api } from '@/shared/api/tauri'
import { listen } from '@tauri-apps/api/event'
import { setTheme } from '@tauri-apps/api/app'
import zhCN from 'ant-design-vue/es/locale/zh_CN'
import CloseRequestDialog from './CloseRequestDialog.vue'
import StartupValidationDialog from './StartupValidationDialog.vue'
import StartupConflictDialog from './StartupConflictDialog.vue'
import ToastBridge from './ToastBridge.vue'
import UnsavedProfilesDialog from './UnsavedProfilesDialog.vue'
import { useAppStore } from '@/stores/appStore'
import { useUpdateStore } from '@/stores/updateStore'
import { useAntdTheme } from '@/app/theme/antdTheme'
import { useThemeMode } from '@/app/theme/useThemeMode'

const store = useAppStore()
const updateStore = useUpdateStore()
const themeMode = computed(() => store.settings.behavior.themeMode)
const { effectiveTheme } = useThemeMode(themeMode)
const themeConfig = useAntdTheme(effectiveTheme)
let updateCheckTimer: ReturnType<typeof window.setTimeout> | undefined

let liveTimer: number | undefined
let releaseListener: (() => void) | undefined
let disposed = false
const network = (window.navigator as typeof window.navigator & { connection?: Pick<typeof window, 'addEventListener' | 'removeEventListener'> }).connection

function refreshLive() {
  if (!document.hidden) void store.refreshLiveServices().catch(() => {})
}

function networkChanged() {
  if (store.status.running && store.settings.behavior.healthInterval) void api.networkRestored().catch(() => {})
}

function preventContextMenu(event: { preventDefault: () => void }) {
  event.preventDefault()
}

watch(
  effectiveTheme,
  (value) => {
    document.documentElement.dataset.theme = value
    document.documentElement.classList.toggle('dark', value === 'dark')
    void setTheme(value).catch(() => {})
  },
  { immediate: true },
)

onMounted(() => {
  document.addEventListener('contextmenu', preventContextMenu, true)
  document.addEventListener('visibilitychange', refreshLive)
  window.addEventListener('online', networkChanged)
  network?.addEventListener('change', networkChanged)
  liveTimer = window.setInterval(refreshLive, 3000)
  void listen('autostart-finished', () => {
    if (!store.loading) void store.refreshStatus().catch(() => {})
  }).then((stop) => {
    if (disposed) stop()
    else releaseListener = stop
  }).catch(() => {})
  void store.bootstrap().then(() => {
    updateCheckTimer = window.setTimeout(() => {
      void updateStore.checkForUpdates({ silent: true })
    }, 8000)
  })
})

onBeforeUnmount(() => {
  disposed = true
  releaseListener?.()
  window.clearInterval(liveTimer)
  window.removeEventListener('online', networkChanged)
  network?.removeEventListener('change', networkChanged)
  document.removeEventListener('visibilitychange', refreshLive)
  document.removeEventListener('contextmenu', preventContextMenu, true)
  if (updateCheckTimer) {
    window.clearTimeout(updateCheckTimer)
  }
})
</script>

<template>
  <a-config-provider :locale="zhCN" :theme="themeConfig" component-size="middle">
    <a-app class="h-full">
      <slot />
      <CloseRequestDialog />
      <StartupValidationDialog />
      <StartupConflictDialog />
      <UnsavedProfilesDialog />
      <ToastBridge />
    </a-app>
  </a-config-provider>
</template>

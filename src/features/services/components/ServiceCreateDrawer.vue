<script setup lang="ts">
import { reactive, ref, watch } from 'vue'
import ServiceForm from './ServiceForm.vue'
import { domainPeer } from '@/shared/domain/validators'
import { defaultServiceDraft } from '@/shared/domain/defaults'
import { useAppStore } from '@/stores/appStore'
import type { ServiceConfig } from '@/shared/types'
import { useServiceDrawer } from '../useServiceDrawer'

const props = defineProps<{
  open: boolean
  copyFromId?: string | null
}>()

const emit = defineEmits<{
  'update:open': [value: boolean]
}>()

const store = useAppStore()
const serviceFormRef = ref()
const form = reactive<ServiceConfig>(defaultServiceDraft())

// Hosts resolves a domain to a single IP, even when it has several local ports.
let allocatedIp = form.localIp
watch(() => form.domain, () => {
  if (form.localIp !== allocatedIp) return
  const shared = domainPeer(store.currentProfile.services, form)
  allocatedIp = shared?.localIp ?? store.nextServiceLocalIp()
  form.localIp = allocatedIp
})

const baseline = ref('')
const { drawerOpen, requestClose } = useServiceDrawer(
  () => props.open, () => JSON.stringify(form) !== baseline.value,
  () => emit('update:open', false),
)

function resetForm() {
  const services = store.currentProfile.services
  const source = services.find((service) => service.id === props.copyFromId)
  allocatedIp = source?.localIp ?? store.nextServiceLocalIp()
  Object.assign(form, defaultServiceDraft(store.currentTunnel.id, allocatedIp))
  if (source) {
    const names = new Set(services.map((item) => item.name))
    const base = `${source.name} 副本`
    let name = base
    for (let n = 2; names.has(name); n++) name = `${base} ${n}`
    Object.assign(form, source, { id: '', name, sortOrder: 0 })
  }
  baseline.value = JSON.stringify(form)
}

watch(
  () => props.open,
  (value) => {
    if (value) resetForm()
  },
  { immediate: true },
)

function recordSuggestedPort(port: number) {
  // An automatically selected copy port should not mark untouched fields as user edits.
  baseline.value = JSON.stringify({ ...JSON.parse(baseline.value), localPort: port })
}

async function submit() {
  if (!store.canEditServices) return
  try {
    await serviceFormRef.value?.validate()
  } catch {
    return
  }
  if (store.addService({ ...form })) {
    emit('update:open', false)
  }
}
</script>

<template>
  <a-drawer v-model:open="drawerOpen" :title="copyFromId ? '复制为新服务' : '添加服务'" width="460">
    <ServiceForm
      v-if="open" ref="serviceFormRef" :model="form" :services="store.currentProfile.services"
      :service-group-options="store.serviceGroupOptions" :tunnels="store.settings.tunnels"
      :readonly="!store.canEditServices" :suggest-on-open="Boolean(copyFromId)"
      @suggested-port="recordSuggestedPort"
    />
    <template #footer>
      <p class="mt-0 text-xs text-[var(--text-muted)]">添加后，还需点击“保存配置”写入更改。</p>
      <div class="flex justify-end gap-2">
        <a-button :disabled="store.loading" @click="requestClose">取消</a-button>
        <a-button type="primary" :disabled="!store.canEditServices" @click="submit">添加到配置</a-button>
      </div>
    </template>
  </a-drawer>
</template>

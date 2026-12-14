<script setup lang="ts">
import { computed, nextTick, onMounted, ref, useId } from 'vue'
import type { FormInstance } from 'ant-design-vue'
import { domainRule, isLoopbackIp, isValidPort, loopbackIpRule, parsePastedEndpoint, portRule, requiredRule } from '@/shared/domain/validators'
import { connectionAddress, listenerAddress } from '@/shared/domain/serviceEndpoint'
import { useLocalListener } from '../useLocalListener'
import type { ServiceConfig, TunnelConfig } from '@/shared/types'

const props = withDefaults(defineProps<{
  model: ServiceConfig
  services?: ServiceConfig[]
  suggestOnOpen?: boolean
  serviceGroupOptions: { value: string }[]
  tunnels: TunnelConfig[]
  readonly?: boolean
}>(), { readonly: false, services: () => [], suggestOnOpen: false })

const emit = defineEmits<{ 'suggested-port': [port: number] }>()
const { mismatch, duplicate, checking, check, warning, suggesting, allocateIp, suggestPort, scheduleCheck } = useLocalListener(props)

onMounted(async () => {
  if (props.suggestOnOpen) {
    const port = await suggestPort()
    if (port != null) emit('suggested-port', port)
  }
})

function pasteEndpoint(event: ClipboardEvent) {
  if (props.readonly) return
  const endpoint = parsePastedEndpoint(event.clipboardData?.getData('text/plain') ?? '')
  if (!endpoint) return
  event.preventDefault()
  Object.assign(props.model, endpoint)
}

const formRef = ref<FormInstance>()
const formName = `service-${useId()}`
const advancedKeys = ref<string[]>([])
const selectedTunnel = computed(() => props.tunnels.find((item) => item.id === props.model.tunnelId))
const localPortHint = computed(() => props.model.port ? `跟随远端（${props.model.port}）` : '留空跟随远端')

async function validate() {
  try {
    await formRef.value?.validate()
    if (duplicate.value || mismatch.value || suggesting.value) {
      formRef.value?.scrollToField('localPort', { block: 'center' })
      throw new Error('请先确认本地监听地址')
    }
  } catch (error) {
    const fields = (error as { errorFields?: { name: string[] }[] }).errorFields || []
    if (fields.some((field) => field.name.includes('localIp'))) advancedKeys.value = ['local']
    await nextTick()
    const first = fields[0]?.name
    if (first) formRef.value?.scrollToField(first, { block: 'center' })
    throw error
  }
}

defineExpose({ validate })
</script>

<template>
  <a-form ref="formRef" :name="formName" :model="model" layout="vertical" :disabled="readonly">
    <a-form-item label="服务名称" name="name" :rules="[{ ...requiredRule('请填写服务名'), whitespace: true }]"><a-input v-model:value="model.name" /></a-form-item>
    <a-form-item label="域名" name="domain" :rules="[domainRule()]">
      <a-input v-model:value="model.domain" placeholder="可粘贴域名和端口，如 es.internal:9200" @paste="pasteEndpoint" />
    </a-form-item>
    <div class="service-endpoint-fields">
      <a-form-item label="远端端口" name="port" :rules="[portRule()]">
        <a-input-number v-model:value="model.port" :min="1" :max="65535" style="width: 100%" />
      </a-form-item>
      <div class="local-port-field">
        <a-form-item label="本地端口" name="localPort" :rules="[portRule({ optional: true })]">
          <a-input-number
            :value="model.localPort ?? undefined" :placeholder="localPortHint" :controls="false" style="width: 100%"
            @update:value="(value) => model.localPort = value == null ? null : Number(value)"
          />
        </a-form-item>
        <a-button
          v-if="!readonly" type="link" size="small" class="allocate-port" :loading="suggesting"
          :disabled="!isLoopbackIp(model.localIp) || !isValidPort(model.port) || !!mismatch"
          @click="suggestPort"
        >自动分配</a-button>
      </div>
    </div>
    <div v-if="!readonly" class="listener-feedback" role="status" aria-live="polite">
      <div v-if="mismatch" class="text-[var(--danger)]">
        与「{{ mismatch.name }}」共用域名，需使用相同的本地 IP。
        <a-button type="link" size="small" @click="allocateIp">使用 {{ mismatch.localIp }}</a-button>
      </div>
      <div v-else-if="suggesting">正在分配可用端口…</div>
      <div v-else-if="duplicate" class="text-[var(--danger)]">
        {{ listenerAddress(model) }} 已由「{{ duplicate.name }}」使用，请更换本地端口。
      </div>
      <div v-else-if="checking">正在检查 {{ listenerAddress(model) }}…</div>
      <div v-else-if="check" :class="check.available ? 'available' : 'occupied'">
        {{ check.message }}
        <span v-for="owner in check.owners" :key="owner.pid + owner.address"> · {{ owner.processName || '未知进程' }} (PID {{ owner.pid }})</span>
        <span v-if="!check.available">。可先保存，启动前请释放端口或重新分配。</span>
        <a-button v-if="!check.available" type="link" size="small" @click="scheduleCheck">重新检查</a-button>
      </div>
      <div v-if="warning" class="occupied">{{ warning }}</div>
    </div>
    <a-form-item label="隧道" name="tunnelId" :rules="[requiredRule('请选择隧道')]">
      <a-select v-model:value="model.tunnelId"><a-select-option v-for="tunnel in tunnels" :key="tunnel.id" :value="tunnel.id">{{ tunnel.name }}</a-select-option></a-select>
    </a-form-item>
    <div v-if="selectedTunnel && model.domain.trim() && model.port" class="mb-5 break-words rounded-lg bg-[var(--panel-subtle)] p-3" aria-label="连接预览">
      <div class="mb-1 text-xs text-[var(--text-muted)]">连接地址 · {{ selectedTunnel.name }}</div>
      <div class="mono text-sm">{{ connectionAddress(model) }}</div>
      <div class="mt-1 text-xs text-[var(--text-secondary)]">{{ listenerAddress(model) }} → {{ model.domain }}:{{ model.port }}</div>
    </div>
    <a-form-item label="分组" name="group"><a-auto-complete v-model:value="model.group" class="w-full" :options="serviceGroupOptions" placeholder="未分组" /></a-form-item>
    <a-form-item label="备注" name="remark"><a-textarea v-model:value="model.remark" :auto-size="{ minRows: 2, maxRows: 4 }" /></a-form-item>
    <a-form-item label="配置启用" name="enabled" extra="保存配置后，下次启动时是否包含此服务。"><a-switch v-model:checked="model.enabled" /></a-form-item>
    <a-collapse v-model:active-key="advancedKeys" ghost class="mb-4">
      <a-collapse-panel key="local" header="高级设置" force-render>
        <a-form-item label="本地 IP" name="localIp" :rules="[loopbackIpRule()]" extra="同一域名共用一个回环地址，使用不同本地端口。">
          <div class="flex gap-2">
            <a-input v-model:value="model.localIp" />
            <a-button v-if="!readonly" @click="allocateIp">自动分配</a-button>
          </div>
        </a-form-item>
      </a-collapse-panel>
    </a-collapse>
  </a-form>
</template>

<style scoped>
.service-endpoint-fields :deep(.ant-form-item) { margin-bottom: 0; }
.local-port-field { position: relative; }
.allocate-port { position: absolute; right: 0; top: 0; padding: 0; font-size: 12px; }
.listener-feedback { font-size: 12px; color: var(--text-secondary); overflow-wrap: anywhere; }
.listener-feedback:not(:empty) { margin-bottom: 16px; }
.available { color: var(--success); }
.occupied { color: var(--warning); }
.service-endpoint-fields { display: grid; margin-bottom: 12px; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 12px; }
@media (max-width: 480px) { .service-endpoint-fields { grid-template-columns: 1fr; gap: 0; } }
</style>

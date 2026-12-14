import { computed, onScopeDispose, ref, watch } from 'vue'
import { api, type LocalListenerCheck } from '@/shared/api/tauri'
import { commandErrorMessage } from '@/shared/api/commandError'
import { listenerPort } from '@/shared/domain/serviceEndpoint'
import { nextLocalIp } from '@/shared/domain/tunnelFactory'
import { domainConflict, domainPeer, findDuplicateListener, isLoopbackIp, isValidPort } from '@/shared/domain/validators'
import type { ServiceConfig } from '@/shared/types'

export function useLocalListener(props: { model: ServiceConfig; services: ServiceConfig[]; readonly: boolean }) {
  const mismatch = computed(() => domainConflict(props.services, props.model))
  const duplicate = computed(() => findDuplicateListener(props.services, props.model))
  const check = ref<LocalListenerCheck>()
  const warning = ref('')
  const suggesting = ref(false)
  const checking = ref(false)
  let timer: ReturnType<typeof setTimeout> | undefined
  let revision = 0

  function invalidate() {
    clearTimeout(timer)
    revision++
    check.value = undefined
    warning.value = ''
    checking.value = suggesting.value = false
  }
  onScopeDispose(invalidate)

  async function probe(token: number, ip: string, port: number) {
    try {
      const result = await api.checkLocalListener(ip, port)
      if (token === revision) check.value = result
    } catch (error) {
      if (token === revision) warning.value = commandErrorMessage(error)
    } finally {
      if (token === revision) checking.value = false
    }
  }

  function scheduleCheck() {
    invalidate()
    const ip = props.model.localIp
    const port = listenerPort(props.model)
    if (props.readonly || mismatch.value || duplicate.value || !isLoopbackIp(ip) || !isValidPort(port)) return
    checking.value = true
    const token = revision
    timer = setTimeout(() => void probe(token, ip, port), 400)
  }

  watch([
    () => props.readonly, () => props.model.id, () => props.model.localIp,
    () => props.model.port, () => props.model.localPort, mismatch, duplicate,
  ], scheduleCheck, { immediate: true, flush: 'sync' })

  function allocateIp() {
    if (props.readonly) return
    const ip = domainPeer(props.services, props.model)?.localIp ?? nextLocalIp(props.services)
    if (ip) props.model.localIp = ip
    else warning.value = '没有空闲的自动分配地址，请手动指定回环地址'
  }

  async function suggestPort() {
    const { localIp, port, id } = props.model
    if (props.readonly || suggesting.value || mismatch.value || !isLoopbackIp(localIp) || !isValidPort(port)) return
    const excluded = props.services
      .filter((service) => service.id !== id && service.localIp === localIp)
      .map(listenerPort)
    const current = listenerPort(props.model)
    if (isValidPort(current) && !excluded.includes(current)) excluded.push(current)
    invalidate()
    suggesting.value = true
    const token = revision
    try {
      const next = await api.suggestLocalPort(localIp, port, excluded)
      if (token !== revision) return
      if (!isValidPort(next) || excluded.includes(next)) throw new Error('未找到可用端口，请手动指定')
      props.model.localPort = next
      return next
    } catch (error) {
      if (token === revision) warning.value = commandErrorMessage(error)
    } finally {
      if (token === revision) suggesting.value = false
    }
  }

  return { mismatch, duplicate, checking, check, warning, suggesting, allocateIp, suggestPort, scheduleCheck }
}

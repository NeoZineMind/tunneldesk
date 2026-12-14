import type { ServiceConfig } from '@/shared/types'

type ServicePorts = Pick<ServiceConfig, 'port' | 'localPort'>

export function listenerPort(service: ServicePorts): number {
  return Number(service.localPort ?? service.port)
}

export function listenerAddress(service: ServicePorts & Pick<ServiceConfig, 'localIp'>): string {
  return `${service.localIp}:${listenerPort(service)}`
}

// The hosts entry resolves the service domain to the local listener.
export function connectionAddress(service: ServicePorts & Pick<ServiceConfig, 'domain'>): string {
  return `${service.domain}:${listenerPort(service)}`
}

import { bucket, buckyos } from 'buckyos'
import { readZonePresentation, type ZonePresentationFields, type ZonePresentationResponse } from '@buckyos/desktop-shared/controlPanel/zonePresentation'
import { publicChannel } from './channel.ts'
import { callRpc, type RpcCallOptions } from './rpc.ts'
import { isMockRuntime } from '../runtime.ts'

export interface BuckyOSInfo {
  schema_version: number
  version: string
  build_version?: string | null
  release_channel: string
  target: string
  installed_at: number
  updated_at: number
}

type RpcResult<T> = Promise<{ data: T | null; error: unknown }>

/** Settings reads and writes: kRPC to control-panel, or the in-browser mock runtime. */
export async function callSettingsRpc<T>(
  method: string,
  params: Record<string, unknown> = {},
  options: RpcCallOptions = {},
): RpcResult<T> {
  if (isMockRuntime()) {
    const { callMockSettings } = await import('./settings_mock.ts')
    return callMockSettings<T>(method, params)
  }
  return callRpc<T>(method, params, options)
}

export const fetchBuckyOSInfo = async (): RpcResult<BuckyOSInfo> =>
  callSettingsRpc<BuckyOSInfo>('system.buckyos_info.get')

export interface BuckyOSDevConfig {
  schema_version: number
  enabled: boolean
  enabled_at?: number | null
  enabled_by?: string | null
}

export const fetchBuckyOSDevConfig = async (): RpcResult<BuckyOSDevConfig> =>
  callSettingsRpc<BuckyOSDevConfig>('system.dev_mode.get')

export const fetchBuckyOSDevModeEnabled = async (): Promise<{
  data: boolean | null
  error: unknown
}> => {
  const { data, error } = await fetchBuckyOSDevConfig()
  return { data: data?.enabled ?? null, error }
}

export const setBuckyOSDevMode = async (
  enabled: boolean,
  options: RpcCallOptions,
): RpcResult<BuckyOSDevConfig> =>
  callSettingsRpc<BuckyOSDevConfig>('system.dev_mode.set', { enabled }, options)

export type { ZonePresentationFields, ZonePresentationResponse }

/** A field left out is kept; `null` clears it back to the document / DID default. */
export type ZonePresentationPatch = Partial<Record<keyof ZonePresentationFields, string | null>>

export const fetchZonePresentation = async (): Promise<{
  data: ZonePresentationResponse | null
  error: unknown
}> => {
  if (isMockRuntime()) {
    const { callMockControlPanel } = await import('./control_panel_mock.ts')
    return callMockControlPanel<ZonePresentationResponse>('zone.presentation.get', {})
  }
  try {
    // Signed-out pages (the login page) read it too.
    return { data: await readZonePresentation(publicChannel), error: null }
  } catch (error) {
    return { data: null, error }
  }
}

export const setZonePresentation = async (
  patch: ZonePresentationPatch,
  options: RpcCallOptions,
): Promise<{ data: ZonePresentationResponse | null; error: unknown }> => {
  if (isMockRuntime()) {
    const { callMockControlPanel } = await import('./control_panel_mock.ts')
    return callMockControlPanel<ZonePresentationResponse>('zone.presentation.set', patch)
  }
  return callRpc<ZonePresentationResponse>('zone.presentation.set', patch, options)
}

// ---- Zone topology (control-panel cluster_mgr / zone_mgr) ----

export interface NetworkEndpoint {
  ip?: string | null
  /** `global`, `private`, `link_local`, `loopback`, … as classified by node_daemon. */
  scope?: string | null
}

export interface NodeStorageVolume {
  mount_point: string
  total_bytes: number
  available_bytes: number
  roles: ('data' | 'storage' | 'wslc')[]
}

/** One device of `zone.devices.list`: `devices/{name}/info` as its node_daemon reports it. */
export interface ZoneDevice {
  name: string
  did?: string
  device_type?: string
  /** `ood` / `gateway` for nodes named by the ZoneDocument, otherwise the device type. */
  role: string
  is_ood: boolean
  /** The node this control-panel runs on. */
  is_local: boolean
  online: boolean
  state?: string | null
  /** Unix seconds of the last report. */
  last_seen?: number | null
  hostname?: string | null
  arch?: string | null
  os?: string | null
  os_version?: string | null
  net_id?: string | null
  ips: string[]
  endpoints?: NetworkEndpoint[]
  ipv6_state?: string | null
  rtcp_port?: number | null
  cpu?: { model?: string | null; cores?: number | null; mhz?: number | null; usage_percent?: number | null }
  memory?: { total_bytes?: number | null; used_bytes?: number | null }
  storage?: { total_bytes?: number | null; used_bytes?: number | null; volumes?: NodeStorageVolume[] }
  gpu?: {
    model: string
    total_mem_bytes?: number | null
    used_mem_bytes?: number | null
    load_percent?: number | null
    tflops?: number | null
  } | null
  /** Set when the node never reported or its report could not be read. */
  info_error?: string | null
}

export interface ZoneDevicesResponse {
  zone_did: string
  hostname?: string | null
  owner_did?: string | null
  /** The SN host named by the Zone document, whether or not traffic goes through it. */
  sn?: string | null
  local_device: string
  online_window_secs: number
  devices: ZoneDevice[]
}

export const fetchZoneDevices = async (): RpcResult<ZoneDevicesResponse> =>
  callSettingsRpc<ZoneDevicesResponse>('zone.devices.list')

export type ZoneCertificateState = 'valid' | 'expired' | 'not_yet_valid' | 'unusable' | 'unknown'

export interface ZoneCertificate {
  host: string
  match_type?: string | null
  /** `acme` when the gateway issues and renews it; anything else was installed by hand. */
  source: string
  issuer?: string | null
  subject?: string | null
  serial_number?: string | null
  not_before?: string | null
  not_after?: string | null
  days_remaining?: number | null
  dns_names: string[]
  fingerprint_sha256?: string | null
  last_renewed_at?: string | null
  state: ZoneCertificateState
  cert_pem?: string | null
}

export interface ZoneCertificatesResponse {
  hostname: string
  /** The node whose identity store was read. */
  node?: string | null
  certificates: ZoneCertificate[]
}

export const fetchZoneCertificates = async (): RpcResult<ZoneCertificatesResponse> =>
  callSettingsRpc<ZoneCertificatesResponse>('zone.certificates.list')

/** `zone.overview`: local Zone files plus an SN DNS self-check. */
export interface ZoneOverviewResponse {
  etcDir: string
  zone: { name: string; domain: string; did: string; ownerDid: string; userName: string; zoneIat: number }
  device: { name: string; did: string; type: string; netId: string }
  sn: {
    url: string
    username: string
    host: string
    ip: string
    dnsARecords: string[]
    dnsTxtRecords: string[]
    digError: string
    selfCertState: boolean
    selfCertStateSource: string
  }
  notes: string[]
}

export const fetchZoneOverview = async (): RpcResult<ZoneOverviewResponse> =>
  callSettingsRpc<ZoneOverviewResponse>('zone.overview')

// ---- Storage ----

/** The signed-in user's buckets, across the apps that keep data for them (installed or not). */
export interface StorageOverview {
  user: string
  buckets: bucket.BucketInfo[]
}

export const fetchStorageOverview = async (): RpcResult<StorageOverview> => {
  if (isMockRuntime()) {
    const { mockStorageOverview } = await import('./settings_mock.ts')
    return { data: mockStorageOverview(), error: null }
  }
  try {
    const user = (await buckyos.getAccountInfo())?.user_id
    if (!user) throw new Error('not signed in')
    const buckets = await buckyos.getBucketClient().list({ scope: 'user' })
    return { data: { user, buckets: buckets.filter((item) => item.owner === user) }, error: null }
  } catch (error) {
    return { data: null, error }
  }
}

/** What the Zone's services keep for everyone (zone-scope buckets: msg-center's messages and attachments, packages, previews): an admin's view. */
export const fetchZoneStorage = async (): RpcResult<bucket.BucketInfo[]> => {
  if (isMockRuntime()) {
    const { mockZoneStorage } = await import('./settings_mock.ts')
    return { data: mockZoneStorage(), error: null }
  }
  try {
    const buckets = await buckyos.getBucketClient().list({ scope: 'zone' })
    return { data: buckets.filter((item) => item.scope === 'zone'), error: null }
  } catch (error) {
    return { data: null, error }
  }
}

/** Deletes one bucket; a documents or collected bucket needs the user's sudo session. */
export const deleteStorageBucket = async (bucketId: string, sessionToken: string | null): RpcResult<{ deleted: boolean }> => {
  if (isMockRuntime()) {
    const { deleteMockStorageBucket } = await import('./settings_mock.ts')
    return { data: deleteMockStorageBucket(bucketId), error: null }
  }
  try {
    return { data: await buckyos.getBucketClient().deleteBucket(bucketId, { sessionToken }), error: null }
  } catch (error) {
    return { data: null, error }
  }
}

/** What one manual named-store collection did (`bucket.collect_garbage`). */
export interface GarbageReport {
  freed_bytes: number
  evicted_objects: number
  evicted_chunks: number
  pins_expired: number
  rounds: number
  /** False when the time budget ran out with garbage left: run it again. */
  complete: boolean
}

export interface GcRecord {
  /** Unix milliseconds. */
  at: number
  trigger: 'background' | 'manual'
  freed_bytes: number
  evicted_objects: number
  evicted_chunks: number
  pins_expired: number
}

/** What the named-store GC did since nfs-server started (`bucket.gc_status`). */
export interface GcStatus {
  /** Whether the background round evicts (`named_store_gc_evict`). */
  evict_enabled: boolean
  /** When the background round last ran, Unix milliseconds; most rounds find nothing and leave no record. */
  last_round_at: number | null
  rounds: number
  last_error: string | null
  /** Newest first, three at most. */
  recent: GcRecord[]
}

export const fetchStorageGcStatus = async (): RpcResult<GcStatus> => {
  if (isMockRuntime()) {
    const { mockStorageGcStatus } = await import('./settings_mock.ts')
    return { data: mockStorageGcStatus(), error: null }
  }
  try {
    return { data: await buckyos.getBucketClient().call<GcStatus>('bucket.gc_status', {}), error: null }
  } catch (error) {
    return { data: null, error }
  }
}

/** Runs the Zone's named-store GC now, until nothing evictable is left (admin only). */
export const collectStorageGarbage = async (): RpcResult<GarbageReport> => {
  if (isMockRuntime()) {
    const { collectMockStorageGarbage } = await import('./settings_mock.ts')
    return { data: collectMockStorageGarbage(), error: null }
  }
  try {
    return { data: await buckyos.getBucketClient().call<GarbageReport>('bucket.collect_garbage', {}), error: null }
  } catch (error) {
    return { data: null, error }
  }
}

// ---- Developer tools ----

export interface ConfigFileSummary {
  name: string
  path: string
  exists: boolean
  sizeBytes: number
  modifiedAt: string
}

export interface GatewayOverviewResponse {
  /** `default` hostname, or how the Zone's own domain is hosted; null when that could not be read. */
  mode: 'default' | 'sn' | 'manual' | 'dns_api' | null
  etcDir: string
  files: ConfigFileSummary[]
  tlsDomains: string[]
  notes: string[]
}

export const fetchGatewayOverview = async (): RpcResult<GatewayOverviewResponse> =>
  callSettingsRpc<GatewayOverviewResponse>('gateway.overview')

export interface GatewayFileResponse {
  name: string
  path: string
  sizeBytes: number
  modifiedAt: string
  content: string
}

export const fetchGatewayFile = async (name: string): RpcResult<GatewayFileResponse> =>
  callSettingsRpc<GatewayFileResponse>('gateway.file.get', { name })

export interface LogService {
  id: string
  label: string
}

export const fetchLogServices = async (): RpcResult<{ services: LogService[] }> =>
  callSettingsRpc<{ services: LogService[] }>('system.logs.list')

export interface LogDownloadTicket {
  /** Same-origin GET URL, valid for `expiresInSec`. */
  url: string
  expiresInSec: number
  filename: string
}

/** Packs the logs of `services` written since `since` (RFC 3339) into a zip and returns its link. */
export const requestLogDownload = async (
  services: string[],
  since: string,
): RpcResult<LogDownloadTicket> =>
  callSettingsRpc<LogDownloadTicket>('system.logs.download', { services, since, mode: 'filtered' })

export type ExtToolsStage = 'queued' | 'downloading' | 'verifying' | 'staging' | 'checking' | 'active' | 'removing' | 'removed' | 'failed' | 'unsupported'

/** `missing`: never downloaded on that node, or what is there is another version. */
export type ExtToolsOnlineState = 'missing' | 'downloading' | 'ready' | 'failed'

/** An online item on one node: its tools roots, the one furthest from ready. A `ready` one with an `error` is still the
 * copy in use, and downloading it again failed. */
export interface ExtToolsOnlineStatus {
  state: ExtToolsOnlineState
  version: string
  size_bytes: number
  downloaded_bytes: number
  error?: string | null
  updated_at_ms: number
}

/** What a package declares of an online item it does not carry: a node downloads it from the upstream. */
export interface ExtToolsOnlineItem {
  id: string
  version: string
  desc?: string
  license?: string
  auto?: boolean
  platforms: Record<string, { size_bytes: number }>
}

export interface ExtToolsManifest {
  object_extensions?: string
  id: string
  version: string
  requires?: Array<{ id: string; version: string }>
  /** `needs`: the online items the command cannot run without. */
  provides: Array<{ command: string; needs?: string[] }>
  platforms: string[]
  size_bytes?: Record<string, number>
  license?: string
  desc?: string
  online?: ExtToolsOnlineItem[]
}

/** Rule 3 as a package was imported or enabled (`pikg_trust`). */
export interface ExtToolsRecord {
  app_id: string
  version: string
  security_level: 'system' | 'trusted' | 'friend' | 'self_signed' | 'stranger' | 'unsigned'
  risk_level: 'low' | 'medium' | 'high'
  signer_did?: string | null
  approved_by: string
  approved_at: number
  source?: { kind: string; referrer?: string; curator?: string; note?: string }
}

export interface ExtToolsCatalogEntry {
  manifest: ExtToolsManifest
  pikg_digest: string
  /** Empty for a package from the seed. */
  content_id: string
  /** Whose package it is. */
  app_id?: string
  app_doc_object_id?: string
  /** Not in the Repo: the seed this BuckyOS release came with; each node installs it from its own copy. */
  seed?: boolean
  record?: ExtToolsRecord | null
}

export interface ExtToolsVersionRef {
  version: string
  pikg_digest: string
  content_id?: string
  seed?: boolean
}

export interface ExtToolsDesired {
  app_id?: string
  version: string
  enabled: boolean
  seed?: boolean
  /** The version this one replaced: the one “back to the previous version” goes to. */
  previous?: ExtToolsVersionRef | null
  record?: ExtToolsRecord | null
  by?: string
  at_ms?: number
}

export interface ExtToolsNodeStatus {
  version: string
  stage: ExtToolsStage
  error?: string | null
  /** By tools root (`native`, `container`); `waiting`: command -> the online items it waits for there. */
  targets?: Record<string, { stage: ExtToolsStage; version?: string | null; error?: string | null; online?: Record<string, ExtToolsOnlineStatus>; waiting?: Record<string, string[]> }>
  online?: Record<string, ExtToolsOnlineStatus>
}

export interface ExtToolsPackage {
  id: string
  /** The publisher the Zone has for this id (enabled, seeded or the only one). */
  app_id?: string
  latest: ExtToolsCatalogEntry | null
  versions: string[] | null
  desired: ExtToolsDesired | null
  /** The Zone's record for it does not read: nodes keep what they have. */
  desired_error?: string | null
  nodes: Record<string, ExtToolsNodeStatus> | null
  /** The version this BuckyOS release ships; `newer`: than what the Zone has. */
  seed?: { version: string; pikg_digest: string; newer: boolean } | null
  /** A newer version of the same publisher, in the Repo or the seed: offered, never done by itself. */
  upgrade?: { version: string; seed: boolean } | null
  /** Other publishers' packages of the same id. */
  others?: Array<{ app_id: string; latest: ExtToolsCatalogEntry; versions: string[] }>
  /** The subscription that brings this package (only `ext-model-loader`, from `local-models`); null otherwise. */
  subscription?: ExtToolsSubscription | null
}

/** A subscription's engine package: what the feed offers now and how the Zone dealt with it. */
export interface ExtToolsSubscription {
  namespace: string
  /** Null while the feed has no item for the package. */
  latest: {
    version: string
    pikg_digest: string
    url: string
    /** `publisher:<DID>` or `preinstalled`. */
    origin: string
    publisher: string | null
    snapshot_iat: number | null
  } | null
  /** The last feed version dealt with: installed, or the Zone already had it or a newer one. */
  handled: { version: string; pikg_digest: string; at_ms: number } | null
  /** The last attempt failed; cleared by the next one that succeeds or finds the Zone up to date. */
  failure: { version: string; message: string; at_ms: number } | null
  running: boolean
  /** The desired record in force was written by the subscription. */
  applied: boolean
}

export interface ExtToolsStatusResponse {
  packages: ExtToolsPackage[]
  nodes: Array<{ id: string; platform?: string | null; containers?: boolean }>
}

export type ExtToolsDecision = 'install' | 'satisfied' | 'upgrade' | 'dev_overwrite' | 'rollback_to_previous'

export interface ExtToolsPlan {
  enable: ExtToolsCatalogEntry[]
  disable: string[]
  errors: string[]
  /** By id, against what the Zone has enabled. */
  decisions?: Record<string, ExtToolsDecision>
  /** Another publisher's package of the same id this takes the place of. */
  replaces?: Array<{ id: string; app_id: string; by_app_id: string }>
  /** E.g. a package that is not in the Repo comes from each node's own seed. */
  notes?: string[]
}

export interface ExtToolsDesiredRequest {
  id: string
  enabled: boolean
  version?: string
  app_id?: string
  /** Back to the previous version: the only way down. */
  rollback?: boolean
  /** Take the place of another publisher's package of the same id. */
  replace?: boolean
}

/** command -> the skills of the caller's Agents that rely on it. */
export interface ExtToolsSkillsResponse {
  commands: Record<string, Array<{ agent_id: string; skill: string }>>
  agents: Array<{ agent_id: string; owner: string; ok: boolean; error?: string }>
}

const desiredParams = (request: ExtToolsDesiredRequest): Record<string, unknown> => ({
  id: request.id,
  enabled: request.enabled,
  ...(request.version ? { version: request.version } : {}),
  ...(request.app_id ? { app_id: request.app_id } : {}),
  ...(request.rollback ? { rollback: true } : {}),
  ...(request.replace ? { replace: true } : {}),
})

export const fetchExtToolsStatus = async (): RpcResult<ExtToolsStatusResponse> =>
  callSettingsRpc<ExtToolsStatusResponse>('ext_tools.status')

export const fetchExtToolsPlan = async (request: ExtToolsDesiredRequest): RpcResult<ExtToolsPlan> =>
  callSettingsRpc<ExtToolsPlan>('ext_tools.plan', desiredParams(request))

export const setExtToolsDesired = async (request: ExtToolsDesiredRequest): RpcResult<{ ok: boolean; plan: ExtToolsPlan }> =>
  callSettingsRpc<{ ok: boolean; plan: ExtToolsPlan }>('ext_tools.set_desired', desiredParams(request))

/** Checks the subscription now and applies its engine package, retrying a failed one (admin). A failed attempt is in
 * `subscription.failure`, not an error. */
export const checkExtToolsFeed = async (): RpcResult<{ ok: boolean; subscription: ExtToolsSubscription }> =>
  callSettingsRpc<{ ok: boolean; subscription: ExtToolsSubscription }>('ext_tools.check_feed')

export const fetchExtToolsSkills = async (): RpcResult<ExtToolsSkillsResponse> =>
  callSettingsRpc<ExtToolsSkillsResponse>('ext_tools.skills')

export interface ExtToolsDownloadResult {
  ok: boolean
  id: string
  item: string
  request_ms: number
  /** The nodes asked; each takes the request on its next round. */
  nodes: string[]
}

/** Asks `node` (or every node that has it) to download online item `item` of package `id` again (admin). */
export const downloadExtToolsOnline = async (id: string, item: string, node?: string): RpcResult<ExtToolsDownloadResult> =>
  callSettingsRpc<ExtToolsDownloadResult>('ext_tools.download', { id, item, ...(node ? { node } : {}) })

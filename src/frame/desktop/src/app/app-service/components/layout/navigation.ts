/* ── App Service navigation types ── */

export type AppServicePage = 'home' | 'detail' | 'install' | 'shelf'

export interface AppServiceNav {
  page: AppServicePage
  serviceId?: string
}

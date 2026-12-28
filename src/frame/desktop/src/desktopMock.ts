const flag = import.meta.env?.VITE_CP_USE_MOCK

export const DESKTOP_USE_MOCK = !!flag && flag !== 'false' && flag !== '0'
  && ['1', 'true', 'yes', 'mock'].includes(String(flag).trim().toLowerCase())

export function loadDesktopMock() {
  if (!DESKTOP_USE_MOCK) throw new Error('Desktop mock is disabled')
  return import('./mock/provider')
}

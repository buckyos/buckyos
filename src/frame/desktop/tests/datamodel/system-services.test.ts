import { systemServiceSettings } from '../../src/app/app-service/data/systemServices.ts'

Deno.test('system services reject ambiguous or malformed settings', () => {
  const row = { service_id: 'aicc', enabled: true }
  for (const value of [null, {}, [row, row], [null], [{ ...row, enabled: 'false' }], [{ ...row, service_id: '../aicc' }]]) {
    let rejected = false
    try {
      systemServiceSettings(value)
    } catch {
      rejected = true
    }
    if (!rejected) throw new Error('Invalid service list accepted')
  }
})

for (const size of [0, 1, 10, 1000]) {
  Deno.test(`map ${size} system service settings`, () => {
    const rows = Array.from({ length: size }, (_, i) => ({ service_id: `service-${i}`, enabled: i % 2 === 0 }))
    const start = performance.now()
    const settings = systemServiceSettings(rows)
    console.log(`${size} services in ${(performance.now() - start).toFixed(3)} ms`)
    if (settings.length !== size || settings.some((item, i) => item.serviceId !== rows[i].service_id || item.enabled !== rows[i].enabled)) {
      throw new Error('Service setting changed while mapping')
    }
  })
}

import { plan, writePreference } from './jump-core.js'
import { DEFAULT_JUMP_BASE_URL, normalizeZoneHostname, zoneActionUrl } from './invoke.js'
import { drawQr } from './qr.js'

const zh = navigator.language.toLowerCase().startsWith('zh')
const tr = (cn, en) => zh ? cn : en
const el = selector => document.querySelector(selector)
const label = (selector, cn, en) => { el(selector).textContent = tr(cn, en) }
const show = selector => { el(selector).hidden = false }
const host = el('#host')
const status = el('[role=status]')
const browser = el('#browser')
const pref = el('#then')
const remember = el('#remember input')
let storage
try { storage = localStorage } catch {}
document.documentElement.lang = zh ? 'zh-CN' : 'en'
const publicBase = DEFAULT_JUMP_BASE_URL

function qr(link, target) {
  const canvas = el('canvas')
  try {
    drawQr(canvas, link)
    canvas.hidden = false
    el('small').textContent = target || tr('在手机上选择 Zone', 'Choose a Zone on your phone')
  } catch {
    canvas.hidden = true
    label('small', '链接过长，请使用上方按钮', 'Link too long for a QR code. Use the buttons above.')
  }
}
function launch(link) {
  label('#help', '没有反应？可在浏览器中继续。微信用户请从菜单选择“在浏览器打开”。', 'Nothing happened? Continue in your browser. In WeChat, open this link in your system browser.')
  try { location.href = link } catch {}
}
function invalid() {
  label('[role=status]', '请输入有效的桌面主机名，不含协议、端口和路径。', 'Enter a desktop hostname without a protocol, port or path.')
  host.focus()
}
function save(name, then) {
  const ok = writePreference(storage, name, then)
  status.textContent = ok ? '' : tr('此浏览器无法保存偏好。', 'Browser preferences unavailable.')
  return ok
}
function start() {
  const view = plan(location.href, storage, publicBase)
  label('label[for=host]', '桌面主机名', 'Desktop hostname')
  label('#client', '用 BuckyOS 客户端打开', 'Open in BuckyOS')
  label('#browser', '在浏览器中前往', 'Continue in browser')
  label('strong', '用手机继续', 'Continue on your phone')
  label('#download', '还没有 BuckyOS？', 'Get BuckyOS')
  label('#edit', '改设置', 'Settings')
  if (view.kind === 'settings') {
    label('h1', '跳转设置', 'Link preferences')
    label('#note', '设置只保存在此浏览器。', 'These settings apply only to this browser.')
    show('#picker')
    show('#settings')
    if (location.origin === DEFAULT_JUMP_BASE_URL) {
      const examples = document.createElement('a')
      examples.href = '/examples/'
      examples.className = 'button'
      examples.textContent = tr('查看 buckyos:// 链接示例', 'Explore buckyos:// links')
      el('#settings').append(examples)
    }
    host.value = view.preference?.current_zone_hostname || ''
    pref.value = view.preference?.then || 'ask'
    label('option[value=ask]', '每次询问', 'Always ask')
    label('option[value=browser]', '直接在浏览器中前往', 'Always use browser')
    label('option[value=client]', '直接用客户端打开', 'Always use BuckyOS')
    label('#save', '保存', 'Save')
    label('#clear', '清除偏好', 'Clear preferences')
    el('#save').onclick = () => {
      if (!zoneActionUrl(host.value, 'app.install')) return invalid()
      if (save(host.value, pref.value)) status.textContent = tr('已保存', 'Saved')
    }
    el('#clear').onclick = () => {
      if (save('', 'ask')) { host.value = ''; pref.value = 'ask'; status.textContent = tr('已清除', 'Cleared') }
    }
    return
  }
  show('#actions')
  const title = {
    'app.install': tr('安装应用', 'Install an app'),
    'file.saveas': tr('保存到 BuckyOS', 'Save to BuckyOS'),
    'owner.reset': tr('重设管理员密码', 'Reset owner password'),
    'share.open': tr('打开分享', 'Open shared files'),
  }
  el('h1').textContent = title[view.action] || tr('打开页面', 'Open page')
  if (view.kind === 'bound') {
    el('#note').textContent = view.host
    browser.href = view.browser
    el('#client').onclick = () => launch(view.raw)
    qr(location.href, view.host)
    addEventListener('load', () => setTimeout(() => launch(view.raw), 0), { once: true })
    return
  }
  show('#picker')
  show('#remember')
  show('#edit')
  label('#note', '选择你的 Zone，前往后再确认操作。', 'Choose your Zone. You’ll confirm the action there.')
  label('#remember span', '以后直接这样做', 'Remember this choice')
  host.value = view.host || ''
  remember.checked = view.then !== 'ask'
  let selected = !!view.host && view.then !== 'ask'
  const refresh = () => {
    status.textContent = ''
    browser.removeAttribute('href')
    if (selected) {
      try {
        const links = view.bind(host.value)
        browser.href = links.browser
        qr(links.qr, normalizeZoneHostname(host.value))
        return links
      } catch {}
    }
    qr(location.href)
  }
  host.oninput = () => { selected = true; refresh() }
  if (view.candidate) {
    show('#candidate')
    el('#candidate').textContent = tr('来源页面建议使用 ', 'Suggested by the source page: ') + view.candidate
    el('#candidate').onclick = () => { host.value = view.candidate; selected = false; refresh(); host.focus() }
  }
  function go(method) {
    if (method === 'client' && !host.value.trim()) return launch(view.raw)
    selected = true
    const links = refresh()
    if (!links) return invalid()
    save(host.value, remember.checked ? method : 'ask')
    if (method === 'client') launch(links.client)
    else location.assign(links.browser)
  }
  browser.tabIndex = 0
  browser.onclick = event => { event.preventDefault(); go('browser') }
  host.onkeydown = e => { if (e.key === 'Enter') go('browser') }
  el('#client').onclick = () => go('client')
  refresh()
  if (view.then !== 'ask') addEventListener('load', () => setTimeout(() => go(view.then), 0), { once: true })
}
try { start() } catch {
  el('#actions').hidden = true
  label('h1', '不支持的操作', 'Unsupported action')
  label('#note', '请检查链接是否完整。', 'Check that the link is complete.')
}
addEventListener('hashchange', () => location.reload())

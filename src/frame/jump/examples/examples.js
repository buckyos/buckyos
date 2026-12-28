import { readPreference } from '../jump-core.js'
import { drawQr } from '../qr.js'
import { exampleLinks, examples } from './links.js'

const messages = {
  settings: ['跳转设置', 'Preferences'],
  title: ['链接示例', 'Examples'],
  intro: ['从网页直接打开 BuckyOS 客户端，或使用 HTTPS 链接在浏览器中继续。', 'Open BuckyOS directly from a web page, or use an HTTPS link to continue in your browser.'],
  save: ['保存图片', 'Save'],
  install: ['安装应用', 'Install'],
  files: ['打开文件', 'Files'],
  privacy: ['隐私设置', 'Privacy'],
  reset: ['重设密码', 'Reset'],
  saveTitle: ['保存图片到 Zone', 'Save an image to your Zone'],
  saveNote: ['选好 Zone 后，可以修改文件名和保存目录。', 'Choose a Zone, then review the file name and destination folder before saving.'],
  saveCta: ['保存到我的 Zone', 'Save to my Zone'],
  installTitle: ['安装文本编辑器', 'Install Text Editor'],
  installNote: ['在目标 Zone 检查应用来源和权限。是否可安装取决于该 Zone 的软件源和你的权限。', 'Review the source and permissions in your Zone. Availability depends on its repositories and your access.'],
  installCta: ['查看安装选项', 'Review installation'],
  filesTitle: ['打开「文件」', 'Open Files'],
  filesNote: ['直接进入指定 Zone 的文件管理器，查看刚保存的图片。', 'Open the file manager in your Zone to find the image you just saved.'],
  filesCta: ['打开文件管理器', 'Open Files'],
  privacyTitle: ['打开隐私设置', 'Open privacy settings'],
  privacyNote: ['用 path 指定应用内的页面。这个链接会打开「设置」中的「隐私」页。', 'Use path to open a page inside an app. This link opens the Privacy page in Settings.'],
  privacyCta: ['打开隐私设置', 'Open privacy settings'],
  resetTitle: ['打开管理员密码重设页', 'Open owner password reset'],
  resetNote: ['仅限 Zone 所有者。打开链接不会修改密码，浏览器会显示手动操作说明。', 'Only the Zone owner can reset the password. Opening the link changes nothing. The browser shows recovery instructions.'],
  resetCta: ['打开重设对话框', 'Open reset dialog'],
  preview: ['预览', 'Preview'],
  host: ['桌面主机名', 'Desktop hostname'],
  required: ['填写你打开桌面时使用的主机名。下方暂用 alice.example 演示。', 'Enter your desktop hostname to try the links. The preview uses alice.example.'],
  invalid: ['请输入有效的主机名，不含协议、端口和路径。', 'Enter a valid hostname without a protocol, port or path.'],
  bound: ['链接只会打开这个 Zone。这里的输入不会修改跳转设置。', 'Links target this Zone only. This does not change your saved preferences.'],
  web: ['用 HTTPS 打开', 'Open via HTTPS'],
  scan: ['扫码', 'QR code'],
  copy: ['复制', 'Copy'],
  copied: ['已复制', 'Copied'],
  manual: ['请手动复制', 'Copy manually'],
  download: ['下载 BuckyOS', 'Get BuckyOS'],
  phone: ['用手机相机扫描，打开同一条 HTTPS 链接。', 'Scan with your phone camera to open the same HTTPS link.'],
  close: ['关闭', 'Close'],
  scheme: ['蓝色按钮使用 buckyos://，需要安装支持该操作的 BuckyOS 客户端。没有反应时可用 HTTPS 打开。', 'The blue button uses buckyos:// and needs a compatible BuckyOS app. If nothing happens, try HTTPS.'],
  https: ['HTTPS 链接让你先选择 Zone，再打开确认页。也可以把这条链接做成二维码。', 'This HTTPS link lets you choose a Zone before opening the confirmation page. You can also share it as a QR code.'],
  zoneHttps: ['HTTPS 链接使用指定 Zone 的 jump 站点。客户端未打开时，可继续访问该 Zone 的网页。', 'This HTTPS link uses the selected Zone’s jump site. If the app doesn’t open, continue in that Zone in your browser.'],
  html: ['将这两个链接放入网页，访客就能选择客户端或 HTTPS 入口。', 'Paste these two links into a web page to offer both the app and HTTPS options.'],
}

const el = selector => document.querySelector(selector)
const formats = document.querySelectorAll('[data-format]')
const input = el('#host')
const modal = el('dialog')
const code = el('#example')
const copy = el('#copy-button')
let zh = navigator.language.toLowerCase().startsWith('zh')
let format = 'scheme'
let links
let copyTimer
const t = key => messages[key][zh ? 0 : 1]
const current = () => Object.hasOwn(examples, location.hash.slice(1)) ? location.hash.slice(1) : 'save'
try { input.value = readPreference(localStorage)?.current_zone_hostname || '' } catch {}

function renderCode() {
  clearTimeout(copyTimer)
  el('#copy-button span').textContent = t('copy')
  for (const tab of formats) tab.setAttribute('aria-pressed', tab.dataset.format === format)
  const usage = format === 'https' && !el('#destination').hidden ? 'zoneHttps' : format
  el('#usage').textContent = t(usage)
  copy.disabled = !links
  code.textContent = ''
  if (!links) return
  if (format === 'html') {
    const anchor = (href, label) => {
      const link = document.createElement('a')
      link.href = href
      link.textContent = label
      return link.outerHTML
    }
    code.textContent = anchor(links.scheme, t(current() + 'Cta')) + '\n' + anchor(links.https, t('web'))
  } else {
    code.textContent = links[format]
  }
}

function updateLinks() {
  const id = current()
  const bound = !el('#destination').hidden
  const host = input.value.trim()
  try {
    links = exampleLinks(id, bound ? host || 'alice.example' : undefined)
  } catch {
    links = undefined
  }
  const active = !!links && (!bound || !!host)
  el('#hint').textContent = t(!links ? 'invalid' : host ? 'bound' : 'required')
  input.setAttribute('aria-invalid', !links)
  for (const [selector, key] of [['#launch', 'scheme'], ['#web', 'https']]) {
    const link = el(selector)
    if (active) link.href = links[key]
    else link.removeAttribute('href')
    link.setAttribute('aria-disabled', !active)
  }
  el('#scan').disabled = !active
  renderCode()
}

function render() {
  const id = current()
  const item = examples[id]
  if (modal.open) modal.close()
  document.documentElement.lang = zh ? 'zh-CN' : 'en'
  document.title = 'buckyos:// ' + t('title') + ' · BuckyOS'
  for (const node of document.querySelectorAll('[data-text]')) node.textContent = t(node.dataset.text)
  el('#language span').textContent = zh ? 'EN' : '中文'
  el('#language').setAttribute('aria-label', zh ? 'English' : '中文')
  el('#close').setAttribute('aria-label', t('close'))
  el('nav').setAttribute('aria-label', t('title'))
  for (const link of document.querySelectorAll('nav a')) {
    if (link.hash === '#' + id) link.setAttribute('aria-current', 'page')
    else link.removeAttribute('aria-current')
  }
  el('#heading').textContent = t(id + 'Title')
  el('#description').textContent = t(id + 'Note')
  el('#launch span').textContent = t(id + 'Cta')
  el('#file').hidden = id !== 'save'
  el('#package').hidden = id !== 'install'
  el('#destination').hidden = id === 'save' || id === 'install'
  el('#action').textContent = item.action
  updateLinks()
  el('article').hidden = false
}

for (const tab of formats) tab.onclick = () => { format = tab.dataset.format; renderCode() }
el('#language').onclick = () => { zh = !zh; render() }
input.oninput = updateLinks
copy.onclick = async () => {
  const label = el('#copy-button span')
  try {
    await navigator.clipboard.writeText(code.textContent)
    label.textContent = t('copied')
  } catch {
    code.focus()
    getSelection().selectAllChildren(code)
    label.textContent = t('manual')
  }
  clearTimeout(copyTimer)
  copyTimer = setTimeout(() => { label.textContent = t('copy') }, 2200)
}
el('#scan').onclick = () => {
  el('#qr-title').textContent = t(current() + 'Title')
  drawQr(el('canvas'), links.https)
  modal.showModal()
}
el('#close').onclick = () => modal.close()
modal.onclick = event => { if (event.target === modal) modal.close() }
addEventListener('hashchange', render)
render()

import { basename } from 'node:path'
import { statSync } from 'node:fs'
import { expect, sha256File, test } from '../../lib/rt.ts'
import { canPlayH264, closePreview, downloadFile, newTestFolder, openFiles, openInPreview, pdfPainted, playMedia, previewSettled, shownImage, uploadFiles, uprightPortrait, waitTransfer } from '../../lib/files.ts'

// 平台冒烟第 3 步：owner 在「我的文件」下建文件夹，上传三个小样本，下载一个回来比对，再用 Preview 打开图片、PDF、视频。
test('SMOKE-3 上传、下载、预览', async ({ rt }) => {
  rt.covers('FILE-01', 'FILE-10', 'FILE-11')
  const photo = rt.sample('S-MEDIA/image/photo.jpg')
  const pdf = rt.sample('S-DOC/pdf/text.pdf')
  const clip = rt.sample('S-MEDIA/video/clip.mp4')
  const samples = [photo, pdf, clip]

  const me = await rt.signIn('owner')
  const page = me.page
  await openFiles(page)
  await newTestFolder(rt, page, 'rtp-smoke3')

  const started = Date.now()
  await uploadFiles(page, samples)
  for (const file of samples) await waitTransfer(page, basename(file), 10 * 60_000)
  rt.timing('上传三个样本', Date.now() - started, { bytes: samples.reduce((sum, f) => sum + statSync(f).size, 0) })
  await rt.shot(page, '上传完成')

  const got = await downloadFile(rt, page, basename(clip))
  rt.timing(`下载 ${basename(clip)}`, got.ms, { bytes: got.size })
  expect(got.sha256, '下载到的文件与原件逐字节一致').toBe(await sha256File(clip))

  let preview = await openInPreview(page, basename(photo))
  let settled = await previewSettled(page)
  expect(settled.status, `图片预览：${JSON.stringify(settled)}`).toBe('ready')
  const image = await shownImage(preview)
  rt.note('图片显示尺寸', JSON.stringify(image))
  // 按样本的 EXIF 方向摆正后是竖的，显示出来也应当是竖的（反之亦然）
  const portrait = uprightPortrait(photo)
  if (portrait !== null) expect(image.height > image.width, '照片按正确方向显示').toBe(portrait)
  await rt.shot(page, '预览-图片')
  await closePreview(page)

  preview = await openInPreview(page, basename(pdf))
  settled = await previewSettled(page)
  expect(settled.status, `PDF 预览：${JSON.stringify(settled)}`).toBe('ready')
  expect(settled.renderer).toBe('pdf')
  rt.note('PDF 第一页的着墨比例', String(await pdfPainted(preview)))
  await rt.shot(page, '预览-PDF')
  await closePreview(page)

  preview = await openInPreview(page, basename(clip))
  settled = await previewSettled(page)
  if (settled.status !== 'ready' && !(await canPlayH264(page))) rt.inconclusive('这个浏览器没有 H.264 解码，视频没能播放：换装了 Google Chrome 的环境再跑')
  expect(settled.status, `视频预览：${JSON.stringify(settled)}`).toBe('ready')
  expect(settled.renderer).toBe('video')
  const played = await playMedia(page, preview)
  rt.note('视频播放', JSON.stringify({ ...played, via: settled.via }))
  await rt.shot(page, '预览-视频')
  await closePreview(page)
})

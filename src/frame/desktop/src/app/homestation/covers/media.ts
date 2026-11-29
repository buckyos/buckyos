/* Covers of media posts, made in the browser at publish time (F4): a video's chosen frame (by default the first one
 * that isn't black), a voice note's embedded picture or a template, a template for files and folders. */

import { embeddedCover } from '../../aiworkspace/ui/media/audioCover'
import { canvasFile, canvasOf, COVER_HEIGHT, COVER_WIDTH } from './draw'
import { drawFilesCover, type FilesCoverData } from './templates'

const FRAME_EDGE = 1280
const PROBE_TIMES = [0, 0.4, 1, 2, 3.5, 5, 8]
const DARK = 18

function waitFor(element: HTMLMediaElement, event: 'loadedmetadata' | 'loadeddata' | 'seeked', timeoutMs = 8000): Promise<void> {
  return new Promise((resolve, reject) => {
    const timer = window.setTimeout(() => finish(new Error('timed out')), timeoutMs)
    const done = () => finish()
    const fail = () => finish(new Error('the video could not be read'))
    const finish = (error?: Error) => {
      window.clearTimeout(timer)
      element.removeEventListener(event, done)
      element.removeEventListener('error', fail)
      if (error) reject(error)
      else resolve()
    }
    element.addEventListener(event, done)
    element.addEventListener('error', fail)
  })
}

export async function seekTo(video: HTMLVideoElement, time: number): Promise<void> {
  if (video.readyState < HTMLMediaElement.HAVE_METADATA) await waitFor(video, 'loadedmetadata')
  const target = Math.max(0, Math.min(time, Number.isFinite(video.duration) ? video.duration - 0.05 : time))
  if (Math.abs(video.currentTime - target) < 0.01 && video.readyState >= HTMLMediaElement.HAVE_CURRENT_DATA) return
  const seeked = waitFor(video, 'seeked')
  video.currentTime = target
  await seeked
}

function brightness(video: HTMLVideoElement): number {
  const { canvas, context } = canvasOf(32, 18)
  context.drawImage(video, 0, 0, canvas.width, canvas.height)
  const data = context.getImageData(0, 0, canvas.width, canvas.height).data
  let sum = 0
  for (let index = 0; index < data.length; index += 4) sum += 0.2126 * data[index] + 0.7152 * data[index + 1] + 0.0722 * data[index + 2]
  return sum / (data.length / 4)
}

/** The time of the first frame that isn't (almost) black, among a few probes into the video. */
export async function firstLitFrame(video: HTMLVideoElement): Promise<number> {
  if (video.readyState < HTMLMediaElement.HAVE_METADATA) await waitFor(video, 'loadedmetadata')
  const duration = Number.isFinite(video.duration) ? video.duration : 0
  for (const time of PROBE_TIMES.filter(time => time < Math.max(duration, 0.01))) {
    await seekTo(video, time)
    if (brightness(video) > DARK) return time
  }
  return Math.min(1, duration / 10)
}

/** The frame the video shows now, as a JPEG at most 1280 px on its long side. */
export async function captureFrame(video: HTMLVideoElement): Promise<File | null> {
  if (!video.videoWidth || !video.videoHeight) return null
  const k = Math.min(1, FRAME_EDGE / Math.max(video.videoWidth, video.videoHeight))
  const { canvas, context } = canvasOf(Math.round(video.videoWidth * k), Math.round(video.videoHeight * k))
  context.drawImage(video, 0, 0, canvas.width, canvas.height)
  return canvasFile(canvas, 'cover.jpg')
}

/** A voice note's embedded picture (ID3 / MP4 / FLAC), as it is. */
export async function embeddedAudioCover(file: File): Promise<File | null> {
  try {
    const picture = embeddedCover(new Uint8Array(await file.arrayBuffer()))
    return picture ? new File([picture.data as BlobPart], picture.mediaType === 'image/png' ? 'cover.png' : 'cover.jpg', { type: picture.mediaType }) : null
  } catch {
    return null
  }
}

export async function filesCoverFile(data: FilesCoverData): Promise<File> {
  const { canvas, context } = canvasOf(COVER_WIDTH, COVER_HEIGHT)
  drawFilesCover(context, data)
  return canvasFile(canvas)
}

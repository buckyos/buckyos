import { canvasFile, canvasOf, COVER_HEIGHT, COVER_WIDTH } from './draw'
import { exportCoverPicture, type CoverPicture } from './picture'
import { drawArticleCover, PICTURE_TEMPLATES, type ArticleCoverData, type ArticleCoverTemplate } from './templates'

/** The long read's cover as it will be published: the template drawn at full size around the first picture. */
export async function articleCoverFile(template: ArticleCoverTemplate, data: Omit<ArticleCoverData, 'picture'>, source?: CoverPicture): Promise<File> {
  const picture = source && PICTURE_TEMPLATES.includes(template) ? await exportCoverPicture(source) : null
  const { canvas, context } = canvasOf(COVER_WIDTH, COVER_HEIGHT)
  drawArticleCover(context, template, { ...data, picture })
  return canvasFile(canvas)
}

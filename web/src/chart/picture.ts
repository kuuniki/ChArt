const BAND = 44
const PAD = 14

/** The chart as an image, with a title above it and the names and values that lie over it as HTML. */
export function drawPicture(shot: HTMLCanvasElement, host: HTMLElement, title: { name: string; about: string; when: string }): HTMLCanvasElement {
  const box = host.getBoundingClientRect()
  const ratio = shot.width / box.width
  const out = document.createElement('canvas')
  out.width = shot.width
  out.height = shot.height + Math.round(BAND * ratio)
  const ctx = out.getContext('2d')!
  const { fontFamily } = getComputedStyle(document.body)
  ctx.fillStyle = '#242029'
  ctx.fillRect(0, 0, out.width, out.height)
  ctx.save()
  ctx.scale(ratio, ratio)
  ctx.textBaseline = 'middle'
  const mid = BAND / 2 + 1
  ctx.font = `700 17px ${fontFamily}`
  ctx.fillStyle = '#ece6ee'
  ctx.fillText(title.name, PAD, mid)
  const after = PAD + ctx.measureText(title.name).width + 10
  ctx.font = `13px ${fontFamily}`
  ctx.fillStyle = '#a89fb1'
  const brand = ctx.measureText('Wickit').width
  const when = ctx.measureText(title.when).width
  const right = box.width - PAD
  ctx.fillText('Wickit', right - brand, mid)
  const free = right - brand - 16
  // On a narrow chart the moment gives way first.
  const about = ctx.measureText(title.about).width
  if (after + about < free) ctx.fillText(title.about, after, mid)
  if (after + about + 24 + when < free) ctx.fillText(title.when, free - when, mid)
  ctx.restore()
  ctx.drawImage(shot, 0, Math.round(BAND * ratio))
  ctx.save()
  ctx.scale(ratio, ratio)
  ctx.translate(-box.left, BAND - box.top)
  for (const layer of host.parentElement?.querySelectorAll<HTMLElement>('.legend, .indicator-rows') ?? []) drawText(ctx, layer)
  ctx.restore()
  return out
}

/** Paints the words of an element where the browser has put them. */
function drawText(ctx: CanvasRenderingContext2D, root: HTMLElement): void {
  const words = document.createTreeWalker(root, NodeFilter.SHOW_TEXT)
  const range = document.createRange()
  ctx.textBaseline = 'alphabetic'
  for (let node = words.nextNode(); node; node = words.nextNode()) {
    const text = node.textContent?.trim()
    const parent = node.parentElement
    if (!text || !parent || parent.closest('.indicator-buttons, .fold')) continue
    const style = getComputedStyle(parent)
    if (style.visibility === 'hidden' || !parent.checkVisibility({ opacityProperty: true })) continue
    range.selectNodeContents(node)
    const at = range.getBoundingClientRect()
    const room = parent.getBoundingClientRect()
    if (at.width === 0 || cutOff(parent, root, at)) continue
    ctx.font = `${style.fontWeight} ${style.fontSize} ${style.fontFamily}`
    ctx.fillStyle = style.color
    const { fontBoundingBoxAscent: up, fontBoundingBoxDescent: down } = ctx.measureText(text)
    ctx.fillText(shorten(ctx, text, Math.min(at.width, room.right - at.left)), at.left, at.top + (at.height + up - down) / 2)
  }
}

/** Whether an element around the words hides them, such as a second line that has no room. */
function cutOff(from: HTMLElement, root: HTMLElement, at: DOMRect): boolean {
  for (let el: HTMLElement | null = from; el && el !== root.parentElement; el = el.parentElement) {
    if (getComputedStyle(el).overflowY === 'visible') continue
    const box = el.getBoundingClientRect()
    const middle = at.top + at.height / 2
    if (middle < box.top || middle > box.bottom) return true
  }
  return false
}

function shorten(ctx: CanvasRenderingContext2D, text: string, room: number): string {
  if (ctx.measureText(text).width <= room + 1) return text
  let end = text.length
  while (end > 1 && ctx.measureText(`${text.slice(0, end)}…`).width > room) end--
  return `${text.slice(0, end).trimEnd()}…`
}

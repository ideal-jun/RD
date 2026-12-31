// Regenerate the checked-in desktop icons on macOS with Node.js and resvg.
// Run from the project root with: node packaging/macos/icons.mjs
import { execFileSync } from 'node:child_process'
import { copyFileSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import assert from 'node:assert/strict'

process.chdir(fileURLToPath(new URL('../../assets/', import.meta.url)))
const out = '../target/icons'
const iconset = out + '/RD.iconset'
const png = n => out + '/' + n + '.png'
mkdirSync(iconset, { recursive: true })

// Rasterize each optical variant at high resolution, then filter once from
// that master for every target. Never enlarge a small PNG or cascade resizes.
function render(source, width, outputs) {
  const master = out + '/' + source + '.png'
  execFileSync('resvg', ['-w', String(width), source + '.svg', master])
  for (const [n, dest] of outputs) {
    execFileSync('sips', ['--resampleWidth', String(n), master, '--out', dest])
  }
}

render('rd-mark', 512, [1, 1.25, 1.5, 1.75, 2].map(scale =>
  [32 * scale, scale === 1 ? 'rd-mark.png' : 'rd-mark@' + scale + 'x.png']
))
const size = n => [n, png(n)]
render('RD-small', 320, [16, 20].map(size))
render('RD-compact', 768, [24, 32, 40, 48].map(size))
render('RD', 4096, [64, 96, 128, 256, 512, 1024].map(size))
copyFileSync(png(256), 'redis-desk.png')

for (const n of [16, 32, 128, 256, 512]) {
  copyFileSync(png(n), iconset + '/icon_' + n + 'x' + n + '.png')
  copyFileSync(png(n * 2), iconset + '/icon_' + n + 'x' + n + '@2x.png')
}
execFileSync('iconutil', ['-c', 'icns', iconset, '-o', 'RD.icns'])

// Windows ICO with one PNG per physical size, including fractional DPI scales.
const sizes = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256]
const header = Buffer.alloc(6 + sizes.length * 16)
header.writeUInt16LE(1, 2)
header.writeUInt16LE(sizes.length, 4)
let offset = header.length
const entries = sizes.map((n, i) => {
  const image = readFileSync(png(n))
  assert.equal(image.readUInt32BE(16), n)
  assert.equal(image.readUInt32BE(20), n)
  const pos = 6 + i * 16
  header[pos] = header[pos + 1] = n % 256
  header.writeUInt16LE(1, pos + 4)
  header.writeUInt16LE(32, pos + 6)
  header.writeUInt32LE(image.length, pos + 8)
  header.writeUInt32LE(offset, pos + 12)
  offset += image.length
  return image
})
writeFileSync('RD.ico', Buffer.concat([header, ...entries]))

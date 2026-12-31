const list = document.getElementById('screens')
const message = document.getElementById('message')
const autostart = document.getElementById('autostart')
const tiles = document.getElementById('tiles')
const targets = document.getElementById('targets')

// What the app said last.
let now = { screens: [], library: [] }
// The screens and the wallpapers as their rows and tiles were made for them, to tell when those must be made again.
// A button that is replaced while it is being clicked loses the click, so they are only made again when needed.
let madeScreens = ''
let madeLibrary = ''
// The screens whose buttons wait for an answer.
const busy = new Set()
// The parts that change, of each screen's row by the screen's id, and of each wallpaper's tile by its file.
const rows = new Map()
const made = new Map()
// The screen that a click on a wallpaper puts the video on.
let target = null
// The small pictures that were fetched, by file, as addresses the page can show.
const pictures = new Map()

function el(tag, className, text) {
  const node = document.createElement(tag)
  if (className) node.className = className
  if (text !== undefined) node.textContent = text
  return node
}

const WHY = {
  user: '',
  away: '',
  fullscreen: ': a full-screen app is open',
  battery: ': the PC is on battery',
  covered: ': a window covers this screen'
}

function words(video) {
  if (!video) return ['Old background', 'muted']
  const { name, stage, paused } = video
  if (stage === 'failed') return [`Windows can't play ${name}. Try another video.`, 'error']
  if (stage === 'blocked') return ['MMWallpaper could not reach the desktop.', 'error']
  if (stage === 'stopped') return [`${name} stopped. Choose it again.`, 'error']
  if (paused) return [`Paused ${name}${WHY[paused] ?? ''}`, '']
  if (stage === 'playing') return [`Playing ${name}`, '']
  return [`Opening ${name}…`, '']
}

const label = (screen) => `Screen ${screen.number}`

function buildScreens(screens) {
  rows.clear()
  list.replaceChildren(...screens.map((screen) => {
    const name = el('p', 'name', label(screen))
    if (screen.main) name.append(el('span', 'muted', ' · Main'))
    name.append(el('span', 'muted', ` · ${screen.width} × ${screen.height}`))
    const state = el('p')
    state.dir = 'auto'
    const choose = el('button', 'primary', 'Choose video')
    choose.addEventListener('click', () => act(screen.id, () => api.chooseVideo(screen.id)))
    const reset = el('button', '', 'Reset old background')
    reset.addEventListener('click', () => act(screen.id, () => api.reset(screen.id)))
    const actions = el('div', 'actions')
    actions.append(choose, reset)
    const item = el('li')
    item.append(name, state, actions)
    rows.set(screen.id, { state, choose, reset })
    return item
  }))

  // The choice of screen for a click on a wallpaper. With one screen there is nothing to choose.
  if (!screens.some((screen) => screen.id === target)) target = (screens.find((screen) => screen.main) ?? screens[0])?.id ?? null
  document.getElementById('target').hidden = screens.length < 2
  targets.replaceChildren(...screens.map((screen) => {
    const button = el('button', '', label(screen))
    button.dataset.screen = screen.id
    button.addEventListener('click', () => {
      target = screen.id
      update()
    })
    return button
  }))
}

function buildLibrary(library) {
  made.clear()
  tiles.replaceChildren(...library.map(({ file, name }) => {
    const picture = el('span', 'picture')
    const where = el('span', 'where')
    const tile = el('button', 'tile')
    tile.title = name
    tile.append(picture, el('span', 'title', name), where)
    tile.dir = 'auto'
    tile.addEventListener('click', () => target && act(target, () => api.useVideo(file, target)))
    const remove = el('button', 'remove', '×')
    remove.title = 'Remove from your wallpapers'
    remove.setAttribute('aria-label', `Remove ${name} from your wallpapers`)
    remove.addEventListener('click', () => act(null, () => api.removeVideo(file)))
    const item = el('li')
    item.append(tile, remove)
    made.set(file, { tile, picture, where })
    return item
  }))
  for (const [file, address] of pictures) {
    if (made.has(file)) continue
    URL.revokeObjectURL(address)
    pictures.delete(file)
  }
  fetchPictures()
}

// One after another, so that a long list does not keep the app busy.
let fetching = false
async function fetchPictures() {
  if (fetching) return
  fetching = true
  for (;;) {
    const item = now.library.find(({ file, missing }) => !missing && !pictures.has(file) && made.has(file))
    if (!item) break
    const { value } = await api.picture(item.file)
    pictures.set(item.file, value ? URL.createObjectURL(new Blob([value], { type: 'image/jpeg' })) : '')
    update()
  }
  fetching = false
}

// Puts the words, the buttons and the tiles in line with what is known.
function update() {
  for (const { id, video } of now.screens) {
    const row = rows.get(id)
    const [text, kind] = words(video)
    row.state.textContent = text
    row.state.className = `state ${kind}`
    row.choose.disabled = busy.has(id)
    row.reset.disabled = busy.has(id) || !video
  }
  for (const button of targets.children) button.setAttribute('aria-pressed', String(button.dataset.screen === target))
  document.getElementById('empty').hidden = now.library.length > 0
  for (const { file, missing } of now.library) {
    const { tile, picture, where } = made.get(file)
    const on = now.screens.filter(({ video }) => video && video.file === file).map(label)
    tile.classList.toggle('used', on.length > 0)
    tile.classList.toggle('missing', missing)
    tile.disabled = missing || !target || busy.has(target)
    where.textContent = missing ? 'File not found' : on.length ? `On ${on.join(', ').toLowerCase()}` : ''
    const address = pictures.get(file)
    if (address) picture.style.backgroundImage = `url("${address}")`
  }
}

async function act(screen, what) {
  if (screen) busy.add(screen)
  update()
  const { error } = await what()
  busy.delete(screen)
  say(error)
  await refresh()
}

function say(error) {
  message.textContent = error ?? ''
  message.hidden = !error
}

// Asks the app how things are. It is the app that knows, because the videos go on while this window is closed.
async function refresh() {
  const { value, error } = await api.state()
  if (error) return say(error)
  now = value
  const screens = JSON.stringify(value.screens.map(({ video, ...screen }) => screen))
  if (screens !== madeScreens) {
    madeScreens = screens
    buildScreens(value.screens)
  }
  const library = JSON.stringify(value.library.map(({ file }) => file))
  if (library !== madeLibrary) {
    madeLibrary = library
    buildLibrary(value.library)
  }
  autostart.checked = value.autostart
  update()
}

autostart.addEventListener('change', async () => {
  const { error } = await api.setAutostart(autostart.checked)
  say(error)
  refresh()
})
document.getElementById('addBtn').addEventListener('click', () => act(null, api.addVideos))

api.onChanged(refresh)
window.addEventListener('focus', refresh)
refresh()

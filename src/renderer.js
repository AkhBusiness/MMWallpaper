const list = document.getElementById('screens')
const message = document.getElementById('message')
const autostart = document.getElementById('autostart')

// The screens as the rows were made for them, to tell when the rows must be made again.
let made = ''
// The screens whose buttons wait for an answer.
const busy = new Set()
// The parts of each screen's row that change, by the screen's id.
const rows = new Map()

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

// Makes the rows again. Only when the screens changed: a button that is replaced while it is being clicked loses the click.
function build(screens) {
  rows.clear()
  list.replaceChildren(...screens.map((screen) => {
    const name = el('p', 'name', `Screen ${screen.number}`)
    if (screen.main) name.append(el('span', 'muted', ' · Main'))
    name.append(el('span', 'muted', ` · ${screen.width} × ${screen.height}`))
    const state = el('p')
    state.dir = 'auto'
    const choose = el('button', 'primary', 'Choose video')
    choose.addEventListener('click', () => act(screen.id, api.chooseVideo))
    const reset = el('button', '', 'Reset old background')
    reset.addEventListener('click', () => act(screen.id, api.reset))
    const actions = el('div', 'actions')
    actions.append(choose, reset)
    const item = el('li')
    item.append(name, state, actions)
    rows.set(screen.id, { state, choose, reset, video: null })
    return item
  }))
}

// Puts the words and the buttons of every row in line with what is known.
function update() {
  for (const [id, row] of rows) {
    const [text, kind] = words(row.video)
    row.state.textContent = text
    row.state.className = `state ${kind}`
    row.choose.disabled = busy.has(id)
    row.reset.disabled = busy.has(id) || !row.video
  }
}

async function act(id, what) {
  busy.add(id)
  update()
  const { error } = await what(id)
  busy.delete(id)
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
  const screens = value.screens.map(({ video, ...screen }) => screen)
  if (JSON.stringify(screens) !== made) {
    made = JSON.stringify(screens)
    build(screens)
  }
  for (const { id, video } of value.screens) rows.get(id).video = video
  autostart.checked = value.autostart
  update()
}

autostart.addEventListener('change', async () => {
  const { error } = await api.setAutostart(autostart.checked)
  say(error)
  refresh()
})

api.onChanged(refresh)
window.addEventListener('focus', refresh)
refresh()

const list = document.getElementById('screens')
const message = document.getElementById('message')

let screens = []
// What each screen shows, by the screen's id: { name, state } or { error }. A screen that is not here has its old background.
const shown = new Map()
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

function words(now) {
  if (!now) return ['Old background', 'muted']
  if (now.error) return [now.error, 'error']
  if (now.state === 'opening') return [`Opening ${now.name}…`, '']
  if (now.state === 'playing') return [`Playing ${now.name}`, '']
  if (now.state === 'failed') return [`Windows can't play ${now.name}. Try another video.`, 'error']
  return ['The video stopped. Choose it again.', 'error']
}

// Makes the rows again. Only when the screens changed: a button that is replaced while it is being clicked loses the click.
function build() {
  rows.clear()
  list.replaceChildren(...screens.map((screen) => {
    const name = el('p', 'name', `Screen ${screen.number}`)
    if (screen.main) name.append(el('span', 'muted', ' · Main'))
    name.append(el('span', 'muted', ` · ${screen.width} × ${screen.height}`))
    const state = el('p')
    state.dir = 'auto'
    const choose = el('button', 'primary', 'Choose video')
    choose.addEventListener('click', () => chooseVideo(screen.id))
    const reset = el('button', '', 'Reset old background')
    reset.addEventListener('click', () => resetScreen(screen.id))
    const actions = el('div', 'actions')
    actions.append(choose, reset)
    const item = el('li')
    item.append(name, state, actions)
    rows.set(screen.id, { state, choose, reset })
    return item
  }))
  update()
}

// Puts the words and the buttons of every row in line with what is known.
function update() {
  for (const [id, row] of rows) {
    const now = shown.get(id)
    const [text, kind] = words(now)
    row.state.textContent = text
    row.state.className = `state ${kind}`
    row.choose.disabled = busy.has(id)
    row.reset.disabled = busy.has(id) || !now || !['opening', 'playing'].includes(now.state)
  }
}

async function chooseVideo(id) {
  busy.add(id)
  update()
  const { value, error } = await api.chooseVideo(id)
  busy.delete(id)
  if (error) shown.set(id, { error })
  else if (value) shown.set(id, { name: value, state: 'opening' }) // nothing changes when no file was chosen
  update()
  if (error) refresh() // the screen may be gone
}

async function resetScreen(id) {
  busy.add(id)
  update()
  await api.reset(id)
  busy.delete(id)
  shown.delete(id)
  update()
}

// Screens can be plugged in, unplugged or changed while the app is open.
async function refresh() {
  const { value, error } = await api.screens()
  message.hidden = !error
  if (error) return void (message.textContent = error)
  if (JSON.stringify(value) === JSON.stringify(screens)) return
  screens = value
  for (const id of shown.keys()) {
    if (!screens.some((screen) => screen.id === id)) shown.delete(id)
  }
  build()
}

api.onWallpaper(({ screen, state }) => {
  const now = shown.get(screen)
  if (!now) return // it was reset in the meantime
  shown.set(screen, { name: now.name, state })
  update()
  if (state === 'stopped') refresh()
})

window.addEventListener('focus', refresh)
refresh()

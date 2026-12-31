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
  rule: ': a rule for a program',
  covered: ': a window covers this screen'
}

function words(video, overAll) {
  if (!video) return ['Old background', 'muted']
  const { name, stage, paused } = video
  if (stage === 'failed') return [`Windows can't play ${name}. Try another video.`, 'error']
  if (stage === 'blocked') return ['MMWallpaper could not reach the desktop.', 'error']
  if (stage === 'stopped') return [`${name} stopped. Choose it again.`, 'error']
  if (stage === 'held') return [`Stopped ${name} for now: a rule for a program`, '']
  const where = overAll ? ', over all screens together' : ''
  if (paused) return [`Paused ${name}${where}${overAll && paused === 'covered' ? ': windows cover all screens' : WHY[paused] ?? ''}`, '']
  if (stage === 'playing') return [`Playing ${name}${where}`, '']
  return [`Opening ${name}${where}…`, '']
}

const label = (screen) => `Screen ${screen.number}`

const EVERY = [[0, 'never'], [1, 'every minute'], [5, 'every 5 minutes'], [10, 'every 10 minutes'], [15, 'every 15 minutes'], [30, 'every 30 minutes'], [60, 'every hour']]
const FITS = [['fill', 'Fill the screen'], ['fit', 'Show all of it'], ['stretch', 'Stretch']]
const SPEEDS = [0.5, 0.75, 1, 1.25, 1.5, 2]
const WIDGETS = [['clock', 'Clock'], ['bars', 'Sound bars']]
// The widget that is being dragged now, as "screen/kind". What the app says about its place is not followed meanwhile.
let dragged = null

function put(box, { x, y, width, height }) {
  box.style.left = `${(x - width / 2) * 100}%`
  box.style.top = `${(y - height / 2) * 100}%`
  box.style.width = `${width * 100}%`
  box.style.height = `${height * 100}%`
}

const widgetOf = (screen, kind) => now.screens.find(({ id }) => id === screen)?.widgets.find((widget) => widget.kind === kind)

// A widget follows the mouse on the small picture, and on the real screen at the same time.
function makeDraggable(box, screen, kind) {
  // One message at a time: the newest place waits while the one before is on its way.
  let sending = false
  let waiting = null
  const send = async (place, keep) => {
    waiting = { place, keep }
    if (sending) return
    sending = true
    while (waiting) {
      const { place, keep } = waiting
      waiting = null
      await api.setWidget(screen, kind, place, keep)
    }
    sending = false
  }
  const move = (widget, x, y, keep) => {
    widget.x = Math.min(Math.max(x, widget.width / 2), 1 - widget.width / 2)
    widget.y = Math.min(Math.max(y, widget.height / 2), 1 - widget.height / 2)
    put(box, widget)
    send({ x: widget.x, y: widget.y }, keep)
  }

  box.addEventListener('pointerdown', (down) => {
    const widget = widgetOf(screen, kind)
    if (!widget || down.button !== 0) return
    const stage = box.parentElement.getBoundingClientRect()
    const from = { x: widget.x, y: widget.y }
    dragged = `${screen}/${kind}`
    box.setPointerCapture(down.pointerId)
    box.classList.add('dragging')
    const at = (e) => [from.x + (e.clientX - down.clientX) / stage.width, from.y + (e.clientY - down.clientY) / stage.height]
    const onMove = (e) => move(widget, ...at(e), false)
    const onEnd = (e) => {
      box.removeEventListener('pointermove', onMove)
      box.removeEventListener('pointerup', onEnd)
      box.removeEventListener('pointercancel', onEnd)
      box.classList.remove('dragging')
      dragged = null
      move(widget, ...at(e), true)
    }
    box.addEventListener('pointermove', onMove)
    box.addEventListener('pointerup', onEnd)
    box.addEventListener('pointercancel', onEnd)
  })
  // The arrow keys move it too, a small step at a time.
  box.addEventListener('keydown', (e) => {
    const step = { ArrowLeft: [-0.01, 0], ArrowRight: [0.01, 0], ArrowUp: [0, -0.01], ArrowDown: [0, 0.01] }[e.key]
    const widget = widgetOf(screen, kind)
    if (!step || !widget) return
    e.preventDefault()
    move(widget, widget.x + step[0], widget.y + step[1], true)
  })
}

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

    // How the video is shown and heard. The place is asked for at each change: a video over all screens has one set of these for all of them.
    const placeNow = () => now.screens.find(({ id }) => id === screen.id)?.place ?? screen.id
    const change = (what, keep = true) => api.setOptions(placeNow(), what, keep).then(() => keep && refresh())
    const fit = el('select')
    for (const [value, text] of FITS) fit.append(new Option(text, value))
    fit.addEventListener('change', () => change({ fit: fit.value }))
    const sound = el('input')
    sound.type = 'checkbox'
    sound.addEventListener('change', () => change({ sound: sound.checked }))
    const volume = el('input')
    Object.assign(volume, { type: 'range', min: 0, max: 100, step: 1, title: 'Volume' })
    volume.setAttribute('aria-label', 'Volume')
    volume.addEventListener('input', () => change({ volume: volume.value / 100 }, false))
    volume.addEventListener('change', () => change({ volume: volume.value / 100 }))
    const speed = el('select')
    for (const value of SPEEDS) speed.append(new Option(`${value}×`, value))
    speed.addEventListener('change', () => change({ speed: Number(speed.value) }))
    const soundLine = el('label', 'check')
    soundLine.append(sound, el('span', '', 'Sound'))
    const sizeLine = el('label', 'pick')
    sizeLine.append(el('span', 'muted', 'Size'), fit)
    const speedLine = el('label', 'pick')
    speedLine.append(el('span', 'muted', 'Speed'), speed)
    // The next of "Your wallpapers" by itself, after some minutes.
    const every = el('select')
    for (const [value, text] of EVERY) every.append(new Option(text, value))
    const order = el('select')
    order.append(new Option('in order', 'order'), new Option('random', 'random'))
    const turn = () => api.setTurns(placeNow(), Number(every.value), order.value === 'random').then(refresh)
    every.addEventListener('change', turn)
    order.addEventListener('change', turn)
    const turnLine = el('label', 'pick')
    turnLine.append(el('span', 'muted', 'Change'), every)
    const options = el('div', 'options')
    options.append(sizeLine, soundLine, volume, speedLine, turnLine, order)

    // The widgets: a switch for each, and a small picture of the screen on which they are dragged to their place.
    const switches = el('div', 'switches')
    switches.append(el('span', 'muted', 'Widgets'))
    const stage = el('div', 'stage')
    stage.style.aspectRatio = `${screen.width} / ${screen.height}`
    const parts = new Map()
    for (const [kind, title] of WIDGETS) {
      const check = el('input')
      check.type = 'checkbox'
      check.addEventListener('change', () => api.setWidget(screen.id, kind, { on: check.checked }).then(refresh))
      const line = el('label', 'check')
      line.append(check, el('span', '', title))
      switches.append(line)
      const box = el('button', 'box', title)
      box.title = `Drag the ${title.toLowerCase()} to its place`
      makeDraggable(box, screen.id, kind)
      stage.append(box)
      parts.set(kind, { check, box })
    }
    const tip = el('p', 'muted tip', 'Drag a widget to its place on the screen.')
    const widgets = el('div', 'widgets')
    widgets.append(switches, stage, tip)

    const item = el('li')
    item.append(name, state, actions, options, widgets)
    rows.set(screen.id, { state, choose, reset, stage, tip, parts, options, fit, sound, volume, speed, every, order })
    return item
  }))

  // The choice of screen for a click on a wallpaper. With one screen there is nothing to choose.
  if (screens.length < 2 && target === '*') target = null
  document.getElementById('target').hidden = screens.length < 2
  // "*" is the app's name for one video over all screens together.
  const choices = [...screens.map((screen) => [screen.id, label(screen)]), ['*', 'All screens together']]
  if (target !== '*' && !screens.some((screen) => screen.id === target)) target = (screens.find((screen) => screen.main) ?? screens[0])?.id ?? null
  targets.replaceChildren(...choices.map(([id, text]) => {
    const button = el('button', '', text)
    button.dataset.screen = id
    button.addEventListener('click', () => {
      target = id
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
  for (const { id, video, place } of now.screens) {
    const row = rows.get(id)
    const [text, kind] = words(video, place === '*')
    row.state.textContent = text
    row.state.className = `state ${kind}`
    row.choose.disabled = busy.has(id)
    row.reset.disabled = busy.has(id) || !video
  }
  for (const { id, video, widgets, options, turns } of now.screens) {
    const row = rows.get(id)
    // Only a screen with a video has something to set.
    row.options.hidden = !video
    row.every.value = String(turns.minutes)
    row.order.value = turns.random ? 'random' : 'order'
    row.order.hidden = turns.minutes === 0
    row.fit.value = options.fit
    row.sound.checked = options.sound
    row.volume.disabled = !options.sound
    // Not while it is being moved: the app's answer would pull it back a step.
    if (document.activeElement !== row.volume) row.volume.value = Math.round(options.volume * 100)
    row.speed.value = String(options.speed)
    for (const widget of widgets) {
      const { check, box } = row.parts.get(widget.kind)
      check.checked = widget.on
      box.hidden = !widget.on
      if (dragged !== `${id}/${widget.kind}`) put(box, widget)
    }
    const any = widgets.some((widget) => widget.on)
    row.stage.hidden = !any
    row.tip.hidden = !any
    // The small picture of the screen shows the video that plays there, when its picture is known.
    const address = video && pictures.get(video.file)
    row.stage.style.backgroundImage = address ? `url("${address}")` : ''
  }
  for (const button of targets.children) button.setAttribute('aria-pressed', String(button.dataset.screen === target))
  document.getElementById('empty').hidden = now.library.length > 0
  for (const { file, missing } of now.library) {
    const { tile, picture, where } = made.get(file)
    const users = now.screens.filter(({ video }) => video && video.file === file)
    const on = users.some(({ place }) => place === '*') ? ['all screens'] : users.map(label)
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
  const screens = JSON.stringify(value.screens.map(({ video, widgets, place, options, turns, ...screen }) => screen))
  if (screens !== madeScreens) {
    madeScreens = screens
    buildScreens(value.screens)
    fill(changePlace, [...value.screens.map((screen) => [screen.id, label(screen)]), ...(value.screens.length > 1 ? [['*', 'All screens together']] : [])])
  }
  const library = JSON.stringify(value.library.map(({ file }) => file))
  if (library !== madeLibrary) {
    madeLibrary = library
    buildLibrary(value.library)
    fill(changeFile, value.library.filter(({ missing }) => !missing).map(({ file, name }) => [file, name]))
  }
  const changes = JSON.stringify(value.changes) + screens
  if (changes !== madeChanges) {
    madeChanges = changes
    buildChanges(value.changes)
  }
  changeForm.querySelector('button').disabled = !changeFile.value || !changePlace.value
  const rules = JSON.stringify(value.rules)
  if (rules !== madeRules) {
    madeRules = rules
    buildRules(value.rules)
  }
  offerPrograms()
  if (!iconsBusy) refreshIcons()
  autostart.checked = value.autostart
  update()
}

// The changes that were asked for ahead, and the form that adds one.
const changeForm = document.getElementById('changeForm')
const [changeKind, changeTime, changeProgram, changeFile, changePlace] = ['changeKind', 'changeTime', 'changeProgram', 'changeFile', 'changePlace'].map((id) => document.getElementById(id))
let madeChanges = ''

// Puts these choices into a list, and keeps the one that was chosen if it is still there.
function fill(select, choices) {
  // A list that is open must not be made again under the mouse, so nothing is done when nothing changed.
  const made = JSON.stringify(choices)
  if (select.dataset.made === made) return
  select.dataset.made = made
  const before = select.value
  select.replaceChildren(...choices.map(([value, text]) => new Option(text, value)))
  if (choices.some(([value]) => value === before)) select.value = before
}

function placeName(place) {
  if (place === '*') return 'all screens together'
  const screen = now.screens.find(({ id }) => id === place)
  return screen ? label(screen).toLowerCase() : 'a screen that is not connected now'
}

function buildChanges(changes) {
  document.getElementById('changes').replaceChildren(...changes.map(({ at, program, name, place }, number) => {
    const when = at ? `At ${at}` : `When ${program} opens`
    const text = el('span', '', `${when}: ${name} on ${placeName(place)}`)
    text.dir = 'auto'
    const remove = el('button', '', 'Remove')
    remove.addEventListener('click', () => act(null, () => api.removeChange(number)))
    const item = el('li')
    item.append(text, remove)
    return item
  }))
}

changeKind.addEventListener('change', async () => {
  const byProgram = changeKind.value === 'program'
  changeTime.hidden = byProgram
  changeProgram.hidden = !byProgram
  if (!byProgram) return
  // The programs that have a window open now.
  const { value } = await api.programs()
  fill(changeProgram, (value ?? []).map((name) => [name, name]))
})

changeForm.addEventListener('submit', (e) => {
  e.preventDefault()
  const when = changeKind.value === 'program' ? { program: changeProgram.value } : { at: changeTime.value }
  act(null, () => api.addChange({ ...when, file: changeFile.value, place: changePlace.value }))
})

// The rules for programs, and the form that adds one.
const ruleForm = document.getElementById('ruleForm')
const [ruleProgram, ruleWhen, ruleAction] = ['ruleProgram', 'ruleWhen', 'ruleAction'].map((id) => document.getElementById(id))
let madeRules = ''
const WHEN = { open: 'is open', sound: 'plays sound' }
const ACTION = { pause: 'pause the videos', stop: 'stop the videos', mute: 'make the videos silent' }

function buildRules(rules) {
  document.getElementById('rules').replaceChildren(...rules.map(({ program, when, action, now: holds }, number) => {
    const text = el('span', '', `While ${program} ${WHEN[when] ?? when}: ${ACTION[action] ?? action}`)
    if (holds) text.append(el('span', 'now', ' · now'))
    const remove = el('button', '', 'Remove')
    remove.addEventListener('click', () => act(null, () => api.removeRule(number)))
    const item = el('li')
    item.append(text, remove)
    return item
  }))
}

// The programs that have a window open now. Asked for again each time the window is looked at.
async function offerPrograms() {
  const { value } = await api.programs()
  fill(ruleProgram, (value ?? []).map((name) => [name, name]))
  ruleForm.querySelector('button').disabled = !ruleProgram.value
}

ruleForm.addEventListener('submit', (e) => {
  e.preventDefault()
  act(null, () => api.addRule(ruleProgram.value, ruleWhen.value, ruleAction.value))
})

// The desktop's own icons.
const [iconSize, iconSizeText, iconsHidden, iconsBack, arrangeForm, arrangeName, shortcut, shortcutBtn] = ['iconSize', 'iconSizeText', 'iconsHidden', 'iconsBack', 'arrangeForm', 'arrangeName', 'shortcut', 'shortcutBtn'].map((id) => document.getElementById(id))
let madeArrangements = ''
// While something is being done to the icons, the controls wait, so that two changes cannot cross.
let iconsBusy = false

async function refreshIcons() {
  const { value } = await api.iconsState()
  if (!value) return
  const reachable = value.size !== null
  for (const control of [iconSize, iconsHidden, shortcutBtn, ...arrangeForm.elements]) control.disabled = iconsBusy || !reachable
  iconsBack.disabled = iconsBusy || !value.changed
  if (reachable && document.activeElement !== iconSize) iconSize.value = value.size
  iconSizeText.textContent = reachable ? `${iconSize.value}` : 'The desktop cannot be reached now.'
  iconsHidden.checked = value.hidden
  fill(shortcut, value.shortcuts.map(({ file, name, changed }) => [file, changed ? `${name} (changed)` : name]))
  shortcutBtn.disabled ||= !shortcut.value
  const arrangements = JSON.stringify(value.saved)
  if (arrangements === madeArrangements) return
  madeArrangements = arrangements
  document.getElementById('arrangements').replaceChildren(...value.saved.map((name, number) => {
    const text = el('span', '', name)
    text.dir = 'auto'
    const use = el('button', 'primary', 'Use')
    use.addEventListener('click', () => changeIcons(() => api.iconsUse(number)))
    const remove = el('button', '', 'Remove')
    remove.addEventListener('click', () => changeIcons(() => api.iconsForget(number)))
    const buttons = el('div', 'row')
    buttons.append(use, remove)
    const item = el('li')
    item.append(text, buttons)
    return item
  }))
}

async function changeIcons(what) {
  iconsBusy = true
  await refreshIcons()
  const { error } = await what()
  iconsBusy = false
  say(error)
  await refreshIcons()
}

iconSize.addEventListener('input', () => (iconSizeText.textContent = iconSize.value))
// Only when the slider is let go: every step makes Windows lay out the whole desktop again.
// What was chosen is read at once: `changeIcons` first shows how things are, which would put the control back.
iconSize.addEventListener('change', () => {
  const size = Number(iconSize.value)
  changeIcons(() => api.iconsSize(size))
})
iconsHidden.addEventListener('change', () => {
  const hidden = iconsHidden.checked
  changeIcons(() => api.iconsHidden(hidden))
})
iconsBack.addEventListener('click', () => changeIcons(api.iconsBack))
shortcutBtn.addEventListener('click', () => {
  const file = shortcut.value
  changeIcons(() => api.shortcutPicture(file))
})
arrangeForm.addEventListener('submit', (e) => {
  e.preventDefault()
  const name = arrangeName.value
  changeIcons(() => api.iconsSave(name)).then(() => (arrangeName.value = ''))
})

autostart.addEventListener('change', async () => {
  const { error } = await api.setAutostart(autostart.checked)
  say(error)
  refresh()
})
document.getElementById('addBtn').addEventListener('click', () => act(null, api.addVideos))

api.onChanged(refresh)
window.addEventListener('focus', refresh)
refresh()

const $ = (id) => document.getElementById(id)

function el(tag, className, text) {
  const node = document.createElement(tag)
  if (className) node.className = className
  if (text !== undefined) node.textContent = text
  return node
}

// What the app said last.
let now = { screens: [], library: [], changes: [], rules: [] }
// The place whose options show at the side: the id of a screen, or "*" for all screens together.
let chosen = null
// One video lies over all screens together, instead of one on each.
let overAll = false
// The screen whose widgets show on the Widgets tab.
let widgetScreen = null
// The places whose controls wait for an answer.
const busy = new Set()
// The small pictures that were fetched, by file, as addresses the page can show.
const pictures = new Map()
// What the lists were last made for, to tell when they must be made again. A button that is replaced
// while it is being clicked loses the click, so nothing is made again without need.
const made = {}

function say(error) {
  $('message').textContent = error ?? ''
  $('message').hidden = !error
}

// Puts these choices into a list, and keeps the one that was chosen if it is still there.
function fill(select, choices) {
  const what = JSON.stringify(choices)
  if (select.dataset.made === what) return
  select.dataset.made = what
  const before = select.value
  select.replaceChildren(...choices.map(([value, text]) => new Option(text, value)))
  if (choices.some(([value]) => String(value) === before)) select.value = before
}

const label = (screen) => `Screen ${screen.number}`
const screenOf = (id) => now.screens.find((screen) => screen.id === id)
const mainScreen = () => now.screens.find((screen) => screen.main) ?? now.screens[0]
// What the app knows about the chosen place. Over all screens, every screen says the same.
const chosenRow = () => (overAll ? now.screens[0] : screenOf(chosen))

function placeName(place) {
  if (place === '*') return 'all screens together'
  const screen = screenOf(place)
  return screen ? label(screen).toLowerCase() : 'a screen that is not connected now'
}

// ---- Tabs ----

const TABS = ['wallpapers', 'editor', 'widgets', 'themes', 'changes', 'icons', 'settings']

function showTab(name) {
  if (!TABS.includes(name)) name = TABS[0]
  for (const tab of TABS) $(`tab-${tab}`).hidden = tab !== name
  for (const button of $('tabs').children) button.setAttribute('aria-selected', String(button.dataset.tab === name))
  document.querySelector('main').scrollTop = 0
  // The editor draws only while its tab shows.
  dispatchEvent(new CustomEvent('tab', { detail: name }))
}
for (const button of $('tabs').children) button.addEventListener('click', () => showTab(button.dataset.tab))

// ---- Wallpapers: the picture of the screens ----

const WHY = {
  user: '',
  away: '',
  fullscreen: ': a full-screen app is open',
  battery: ': the PC is on battery',
  rule: ': a rule for a program',
  covered: ': a window covers this screen'
}

function words(video) {
  if (!video) return ['Old background', 'muted']
  const { name, stage, paused } = video
  if (stage === 'failed') return [video.look ? `Windows can't read ${name}. Try another picture.` : `Windows can't play ${name}. Try another video.`, 'error']
  if (stage === 'blocked') return ['MMWallpaper could not reach the desktop.', 'error']
  if (stage === 'stopped') return [`${name} stopped. Put it on the screen again.`, 'error']
  if (stage === 'held') return [`Stopped ${name} for now: a rule for a program`, '']
  if (paused) return [`Paused ${name}${overAll && paused === 'covered' ? ': windows cover all screens' : WHY[paused] ?? ''}`, '']
  if (stage === 'playing') return [`${video.look || video.scene ? 'Showing' : 'Playing'} ${name}`, '']
  return [`Opening ${name}…`, '']
}

const map = $('map')
const boxes = new Map()

// Draws the screens as they stand side by side, each a button that can be chosen and dropped on.
function buildMap(screens) {
  boxes.clear()
  const left = Math.min(...screens.map((s) => s.left))
  const top = Math.min(...screens.map((s) => s.top))
  const wide = Math.max(...screens.map((s) => s.left + s.width)) - left
  const high = Math.max(...screens.map((s) => s.top + s.height)) - top
  map.style.aspectRatio = `${wide} / ${high}`
  // Never higher than 170 pixels, however the screens stand.
  map.style.maxWidth = `${Math.round(170 * wide / high)}px`
  map.replaceChildren(...screens.map((screen) => {
    const box = el('button', 'screen')
    box.dataset.screen = screen.id
    box.style.left = `${(screen.left - left) / wide * 100}%`
    box.style.top = `${(screen.top - top) / high * 100}%`
    box.style.width = `${screen.width / wide * 100}%`
    box.style.height = `${screen.height / high * 100}%`
    const playing = el('span', 'playing')
    box.append(el('span', 'number', screen.main ? `${screen.number} · Main` : String(screen.number)), playing)
    box.addEventListener('click', () => {
      chosen = overAll ? '*' : screen.id
      update()
    })
    boxes.set(screen.id, { box, playing })
    return box
  }))
  $('mode').hidden = screens.length < 2
}

// The place that something dropped at this spot of the window goes to, if it is over a screen.
function placeAt(x, y) {
  const box = document.elementFromPoint(x, y)?.closest('.screen')
  return box ? (overAll ? '*' : box.dataset.screen) : null
}

// Lights up the screen under the mouse while something is dragged over it. Over all screens, all of them.
function light(place) {
  map.classList.toggle('over', place === '*')
  for (const [id, { box }] of boxes) box.classList.toggle('over', place === id)
}

async function act(place, what) {
  if (place) busy.add(place)
  update()
  const { error } = await what()
  busy.delete(place)
  say(error)
  await refresh()
}

// One video over all screens, or one on each. The video that plays moves along.
async function setMode(all) {
  if (all === overAll) return
  const from = all ? (screenOf(chosen)?.video ?? mainScreen()?.video ?? now.screens.find((s) => s.video)?.video) : now.screens[0]?.video
  overAll = all
  chosen = all ? '*' : mainScreen()?.id ?? null
  if (from) await act(chosen, () => api.useVideo(from.file, chosen))
  else update()
}
$('modeEach').addEventListener('click', () => setMode(false))
$('modeAll').addEventListener('click', () => setMode(true))

// ---- Wallpapers: the list ----

const tiles = $('tiles')
const tilesOf = new Map()

function buildLibrary(library) {
  tilesOf.clear()
  tiles.replaceChildren(...library.map(({ file, name, page }) => {
    // A web page has no picture until it was shown once.
    const picture = el('span', 'picture', page ? 'Web page' : undefined)
    const where = el('span', 'where')
    const tile = el('button', 'tile')
    tile.title = `${page ? file : name}: drag it onto a screen`
    tile.dir = 'auto'
    tile.append(picture, el('span', 'title', name), where)
    makeTileDraggable(tile, file)
    const remove = el('button', 'remove', '×')
    remove.title = 'Remove from your wallpapers'
    remove.setAttribute('aria-label', `Remove ${name} from your wallpapers`)
    remove.addEventListener('click', () => act(null, () => api.removeVideo(file)))
    const item = el('li')
    item.append(tile, remove)
    tilesOf.set(file, { tile, picture, where })
    return item
  }))
  for (const [file, address] of pictures) {
    if (tilesOf.has(file)) continue
    URL.revokeObjectURL(address)
    pictures.delete(file)
  }
  fetchPictures()
}

// A video is dragged onto a screen with the mouse. A plain click puts it on the chosen screen.
function makeTileDraggable(tile, file) {
  let dragged = false
  tile.addEventListener('pointerdown', (down) => {
    if (down.button !== 0 || tile.disabled) return
    let ghost = null
    const move = (e) => {
      if (!ghost) {
        // A small shake of the hand is still a click.
        if (Math.hypot(e.clientX - down.clientX, e.clientY - down.clientY) < 6) return
        ghost = el('div', 'ghost')
        const address = pictures.get(file)
        if (address) ghost.style.backgroundImage = `url("${address}")`
        document.body.append(ghost)
        tile.setPointerCapture(down.pointerId)
        dragged = true
      }
      ghost.style.left = `${e.clientX}px`
      ghost.style.top = `${e.clientY}px`
      light(placeAt(e.clientX, e.clientY))
    }
    const end = (e) => {
      tile.removeEventListener('pointermove', move)
      tile.removeEventListener('pointerup', end)
      tile.removeEventListener('pointercancel', end)
      if (!ghost) return
      ghost.remove()
      light(null)
      const place = e.type === 'pointerup' ? placeAt(e.clientX, e.clientY) : null
      if (!place) return
      chosen = place
      act(place, () => api.useVideo(file, place))
    }
    tile.addEventListener('pointermove', move)
    tile.addEventListener('pointerup', end)
    tile.addEventListener('pointercancel', end)
  })
  tile.addEventListener('click', () => {
    // The click that ends a drag is not a click.
    if (dragged) return void (dragged = false)
    const place = overAll ? '*' : chosen
    if (place) act(place, () => api.useVideo(file, place))
  })
}

// One after another, so that a long list does not keep the app busy.
let fetching = false
async function fetchPictures() {
  if (fetching) return
  fetching = true
  for (;;) {
    const item = now.library.find(({ file, missing }) => !missing && !pictures.has(file) && tilesOf.has(file))
    if (!item) break
    const { value } = await api.picture(item.file)
    pictures.set(item.file, value ? URL.createObjectURL(new Blob([value], { type: 'image/jpeg' })) : '')
    update()
  }
  fetching = false
}

$('addBtn').addEventListener('click', () => act(null, api.addVideos))

// A web page is added by its link.
$('pageBtn').addEventListener('click', () => {
  $('pageForm').hidden = !$('pageForm').hidden
  $('pageBtn').setAttribute('aria-expanded', String(!$('pageForm').hidden))
  if (!$('pageForm').hidden) $('pageAddress').focus()
})
$('pageForm').addEventListener('submit', async (e) => {
  e.preventDefault()
  const { error } = await api.addPage($('pageAddress').value)
  say(error)
  if (error) return
  $('pageAddress').value = ''
  $('pageForm').hidden = true
  $('pageBtn').setAttribute('aria-expanded', 'false')
  refresh()
})

// A picture of a web page was taken: those without one are asked for again.
api.onPictured(() => {
  for (const [file, address] of pictures) if (!address) pictures.delete(file)
  fetchPictures()
})

// Files dragged in from Explorer: on a screen they play there, anywhere else they are only added.
api.onFilesOver((what, at, files) => {
  const onWallpapers = !$('tab-wallpapers').hidden
  if (what !== 'drop') return light(what === 'over' && onWallpapers ? placeAt(at.x, at.y) : null)
  light(null)
  const place = onWallpapers ? placeAt(at.x, at.y) : null
  if (place) chosen = place
  showTab('wallpapers')
  act(place, () => api.dropVideos(files, place))
})

// ---- Wallpapers: what the chosen place has ----

const EVERY = [[0, 'never'], [1, 'every minute'], [5, 'every 5 minutes'], [10, 'every 10 minutes'], [15, 'every 15 minutes'], [30, 'every 30 minutes'], [60, 'every hour']]
const FITS = [['fill', 'Fill the screen'], ['fit', 'Show all of it'], ['stretch', 'Stretch']]
const SPEEDS = [0.5, 0.75, 1, 1.25, 1.5, 2]
fill($('fit'), FITS)
fill($('speed'), SPEEDS.map((value) => [value, `${value}×`]))
fill($('every'), EVERY)

const placeNow = () => (overAll ? '*' : chosen)
const setOption = (what, keep = true) => api.setOptions(placeNow(), what, keep).then(() => keep && refresh())
$('fit').addEventListener('change', () => setOption({ fit: $('fit').value }))
$('sound').addEventListener('change', () => setOption({ sound: $('sound').checked }))
$('volume').addEventListener('input', () => setOption({ volume: $('volume').value / 100 }, false))
$('volume').addEventListener('change', () => setOption({ volume: $('volume').value / 100 }))
$('speed').addEventListener('change', () => setOption({ speed: Number($('speed').value) }))
const setTurns = () => api.setTurns(placeNow(), Number($('every').value), $('order').value === 'random').then(refresh)
$('every').addEventListener('change', setTurns)
$('order').addEventListener('change', setTurns)
$('editBtn').addEventListener('click', () => {
  const file = chosenRow()?.video?.file
  if (file) editorOpen(file)
})
$('resetBtn').addEventListener('click', () => {
  const place = placeNow()
  if (place) act(place, () => api.reset(overAll ? now.screens[0].id : place))
})

// ---- Wallpapers: the effects and colors of a picture ----

const LOOKS = [...document.querySelectorAll('[data-look]')]
const COLORS = ['brightness', 'contrast', 'color', 'hue']
// The picture whose sliders are shown. The colors open by themselves when another picture comes that has some.
let lookOfFile = null
// The sliders go from 0 or -100 to 100, the app counts from 0 or -1 to 1. Only the hue is in degrees on both sides.
const lookOf = (slider) => (slider.dataset.look === 'hue' ? Number(slider.value) : slider.value / 100)
const sliderAt = (slider, look) => Math.round(slider.dataset.look === 'hue' ? look.hue : look[slider.dataset.look] * 100)
function setLook(change, keep) {
  const file = chosenRow()?.video?.file
  if (file) api.setLook(file, change, keep).then(() => keep && refresh())
}
for (const slider of LOOKS) {
  slider.setAttribute('aria-label', slider.previousElementSibling.textContent)
  slider.addEventListener('input', () => setLook({ [slider.dataset.look]: lookOf(slider) }, false))
  slider.addEventListener('change', () => setLook({ [slider.dataset.look]: lookOf(slider) }, true))
}
$('plainBtn').addEventListener('click', () => setLook(Object.fromEntries(LOOKS.map((slider) => [slider.dataset.look, 0])), true))

// ---- Widgets ----

// Each with its name, and a shorter one where the name does not fit the widget's small box.
const WIDGETS = [['clock', 'Clock'], ['bars', 'Sound bars'], ['meter', 'Processor and memory', 'Processor'], ['weather', 'Weather']]
// The designs that a kind of widget has, in the order the app knows them by. The sound bars have one.
const DESIGNS = { clock: ['Digits', 'Hands', 'Cards', 'Day'], meter: ['Bars', 'Rings', 'Graph'], weather: ['Words', 'Picture', 'One line'] }
// The widget that is being dragged now. What the app says about its place is not followed meanwhile.
let dragged = null
const parts = new Map()

function put(box, { x, y, width, height }) {
  box.style.left = `${(x - width / 2) * 100}%`
  box.style.top = `${(y - height / 2) * 100}%`
  box.style.width = `${width * 100}%`
  box.style.height = `${height * 100}%`
}

const widgetOf = (kind) => screenOf(widgetScreen)?.widgets.find((widget) => widget.kind === kind)

for (const [kind, title, short = title] of WIDGETS) {
  const check = el('input')
  check.type = 'checkbox'
  check.addEventListener('change', () => {
    const on = check.checked
    api.setWidget(widgetScreen, kind, { on }).then(refresh)
  })
  const line = el('label', 'check')
  line.append(check, el('span', '', title))
  // Beside the switch: which design the widget has, where there is more than one.
  let design = null
  if (DESIGNS[kind]) {
    design = el('select')
    design.setAttribute('aria-label', `Design of the ${title.toLowerCase()}`)
    design.title = `How the ${title.toLowerCase()} looks`
    fill(design, DESIGNS[kind].map((name, number) => [number, name]))
    design.addEventListener('change', () => api.setWidget(widgetScreen, kind, { design: Number(design.value) }).then(refresh))
    const pair = el('span', 'pair')
    pair.append(line, design)
    $('switches').append(pair)
  } else {
    $('switches').append(line)
  }
  const box = el('button', 'box', short)
  box.title = `Drag the ${title.toLowerCase()} to its place`
  makeWidgetDraggable(box, kind)
  $('stage').append(box)
  parts.set(kind, { check, box, design })
}

// One more switch: whether this screen's widgets lie on plates of glass.
const glass = el('input')
glass.type = 'checkbox'
glass.addEventListener('change', () => api.setWidget(widgetScreen, 'clock', { glass: glass.checked }).then(refresh))
const glassLine = el('label', 'check')
glassLine.title = 'A plate behind each widget that shows the wallpaper blurred, so that the widget is easy to read'
glassLine.append(glass, el('span', '', 'Glass plate'))
$('switches').append(glassLine)

// The weather widget's place: a city is typed, found at the weather service, and chosen from the matches.
$('weatherForm').addEventListener('submit', async (e) => {
  e.preventDefault()
  $('weatherFound').replaceChildren()
  const { value, error } = await api.weatherFind($('weatherName').value)
  say(error)
  if (error) return
  if (!value.length) return say(`No place called "${$('weatherName').value.trim()}" was found. Check the spelling, or try a larger city nearby.`)
  $('weatherFound').replaceChildren(...value.map(({ label, place }) => {
    const choose = el('button', '', 'Use')
    choose.setAttribute('aria-label', `Use ${label}`)
    choose.addEventListener('click', async () => {
      await api.weatherSet({ place })
      $('weatherFound').replaceChildren()
      $('weatherName').value = ''
      refresh()
    })
    const item = el('li')
    item.append(choose, el('span', '', label))
    return item
  }))
})
$('weatherUnit').addEventListener('change', () => api.weatherSet({ fahrenheit: $('weatherUnit').value === 'f' }).then(refresh))

// A widget follows the mouse on the small picture, and on the real screen at the same time.
function makeWidgetDraggable(box, kind) {
  // One message at a time: the newest place waits while the one before is on its way.
  let sending = false
  let waiting = null
  const send = async (screen, place, keep) => {
    waiting = { screen, place, keep }
    if (sending) return
    sending = true
    while (waiting) {
      const { screen, place, keep } = waiting
      waiting = null
      await api.setWidget(screen, kind, place, keep)
    }
    sending = false
  }
  const move = (widget, x, y, keep) => {
    widget.x = Math.min(Math.max(x, widget.width / 2), 1 - widget.width / 2)
    widget.y = Math.min(Math.max(y, widget.height / 2), 1 - widget.height / 2)
    put(box, widget)
    send(widgetScreen, { x: widget.x, y: widget.y }, keep)
  }

  box.addEventListener('pointerdown', (down) => {
    const widget = widgetOf(kind)
    if (!widget || down.button !== 0) return
    const stage = $('stage').getBoundingClientRect()
    const from = { x: widget.x, y: widget.y }
    dragged = kind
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
    const widget = widgetOf(kind)
    if (!step || !widget) return
    e.preventDefault()
    move(widget, widget.x + step[0], widget.y + step[1], true)
  })
}

function buildWidgetScreens(screens) {
  $('widgetScreens').hidden = screens.length < 2
  $('widgetScreens').replaceChildren(...screens.map((screen) => {
    const button = el('button', '', screen.main ? `${label(screen)} · Main` : label(screen))
    button.dataset.screen = screen.id
    button.addEventListener('click', () => {
      widgetScreen = screen.id
      update()
    })
    return button
  }))
}

// ---- Changes and rules ----

const changeForm = $('changeForm')
const ruleForm = $('ruleForm')

function buildChanges(changes) {
  $('changes').replaceChildren(...changes.map(({ at, program, name, place }, number) => {
    const text = el('span', '', `${at ? `At ${at}` : `When ${program} opens`}: ${name} on ${placeName(place)}`)
    text.dir = 'auto'
    const remove = el('button', '', 'Remove')
    remove.addEventListener('click', () => act(null, () => api.removeChange(number)))
    const item = el('li')
    item.append(text, remove)
    return item
  }))
}

$('changeKind').addEventListener('change', async () => {
  const byProgram = $('changeKind').value === 'program'
  $('changeTime').hidden = byProgram
  $('changeProgram').hidden = !byProgram
  if (!byProgram) return
  const { value } = await api.programs()
  fill($('changeProgram'), (value ?? []).map((name) => [name, name]))
})

changeForm.addEventListener('submit', (e) => {
  e.preventDefault()
  const when = $('changeKind').value === 'program' ? { program: $('changeProgram').value } : { at: $('changeTime').value }
  act(null, () => api.addChange({ ...when, file: $('changeFile').value, place: $('changePlace').value }))
})

const WHEN = { open: 'is open', sound: 'plays sound' }
const ACTION = { pause: 'pause the videos', stop: 'stop the videos', mute: 'make the videos silent' }

function buildRules(rules) {
  $('rules').replaceChildren(...rules.map(({ program, when, action, now: holds }, number) => {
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
  fill($('ruleProgram'), (value ?? []).map((name) => [name, name]))
  ruleForm.querySelector('button').disabled = !$('ruleProgram').value
}

ruleForm.addEventListener('submit', (e) => {
  e.preventDefault()
  act(null, () => api.addRule($('ruleProgram').value, $('ruleWhen').value, $('ruleAction').value))
})

// ---- Desktop icons ----

const iconSize = $('iconSize')
const arrangeForm = $('arrangeForm')
// While something is being done to the icons, the controls wait, so that two changes cannot cross.
let iconsBusy = false

async function refreshIcons() {
  const { value } = await api.iconsState()
  if (!value) return
  const reachable = value.size !== null
  for (const control of [iconSize, $('iconsHidden'), $('shortcutBtn'), ...arrangeForm.elements]) control.disabled = iconsBusy || !reachable
  $('iconsBack').disabled = iconsBusy || !value.changed
  if (reachable && document.activeElement !== iconSize) iconSize.value = value.size
  $('iconSizeText').textContent = reachable ? `${iconSize.value}` : 'The desktop cannot be reached now.'
  $('iconsHidden').checked = value.hidden
  fill($('shortcut'), value.shortcuts.map(({ file, name, changed }) => [file, changed ? `${name} (changed)` : name]))
  $('shortcutBtn').disabled ||= !$('shortcut').value
  const arrangements = JSON.stringify(value.saved)
  if (arrangements === made.arrangements) return
  made.arrangements = arrangements
  $('arrangements').replaceChildren(...value.saved.map((name, number) => {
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

iconSize.addEventListener('input', () => ($('iconSizeText').textContent = iconSize.value))
// What was chosen is read at once: `changeIcons` first shows how things are, which would put the control back.
// The size only when the slider is let go: every step makes Windows lay out the whole desktop again.
iconSize.addEventListener('change', () => {
  const size = Number(iconSize.value)
  changeIcons(() => api.iconsSize(size))
})
$('iconsHidden').addEventListener('change', () => {
  const hidden = $('iconsHidden').checked
  changeIcons(() => api.iconsHidden(hidden))
})
$('iconsBack').addEventListener('click', () => changeIcons(api.iconsBack))
$('shortcutBtn').addEventListener('click', () => {
  const file = $('shortcut').value
  changeIcons(() => api.shortcutPicture(file))
})
arrangeForm.addEventListener('submit', (e) => {
  e.preventDefault()
  const name = $('arrangeName').value
  changeIcons(() => api.iconsSave(name)).then(() => ($('arrangeName').value = ''))
})

// ---- Settings ----

$('autostart').addEventListener('change', async () => {
  const { error } = await api.setAutostart($('autostart').checked)
  say(error)
  refresh()
})

// ---- All of it ----

// Puts every word, picture and control in line with what is known.
function update() {
  // The screens.
  for (const screen of now.screens) {
    const { box, playing } = boxes.get(screen.id)
    box.classList.toggle('chosen', overAll || chosen === screen.id)
    playing.textContent = screen.video ? `${screen.video.name}${screen.video.paused ? ' · paused' : ''}` : 'Old background'
    const address = screen.video && pictures.get(screen.video.file)
    box.style.backgroundImage = address ? `url("${address}")` : ''
  }
  $('modeEach').setAttribute('aria-pressed', String(!overAll))
  $('modeAll').setAttribute('aria-pressed', String(overAll))
  $('mapTip').textContent = overAll ? 'Drag a wallpaper onto the screens, or click one.' : now.screens.length > 1 ? 'Drag a wallpaper onto a screen, or click a screen and then a wallpaper.' : 'Drag a wallpaper onto the screen, or click one.'

  // What the chosen place has.
  const row = chosenRow()
  const place = placeNow()
  if (row) {
    $('panelTitle').textContent = overAll ? 'All screens together' : label(row)
    $('panelSize').textContent = overAll ? 'One wallpaper over all of them' : `${row.main ? 'Main · ' : ''}${row.width} × ${row.height}`
    const [text, kind] = words(row.video)
    $('panelState').textContent = text
    $('panelState').className = `small ${kind}`
    $('panelOptions').hidden = !row.video
    $('resetBtn').hidden = !row.video
    $('resetBtn').disabled = busy.has(place)
    // A web page lays itself out, has no speed, and can only be heard or not.
    const page = Boolean(row.video?.page)
    $('fitLine').hidden = page
    $('speedLine').hidden = page
    // A picture makes no sound. It has effects and colors of its own. A scene's are set in the editor.
    const look = row.video?.look
    const scene = Boolean(row.video?.scene)
    $('soundLine').hidden = Boolean(look) || scene
    $('volume').hidden = page || Boolean(look) || scene
    $('editBtn').hidden = !scene
    $('lookBox').hidden = !look
    if (look && lookOfFile !== row.video.file) {
      lookOfFile = row.video.file
      $('colorsBox').open = COLORS.some((name) => look[name] !== 0)
    }
    if (look) {
      // Not the one that is being moved: the app's answer would pull it back a step.
      for (const slider of LOOKS) if (document.activeElement !== slider) slider.value = sliderAt(slider, look)
      $('plainBtn').disabled = LOOKS.every((slider) => sliderAt(slider, look) === 0)
    }
    $('fit').value = row.options.fit
    $('sound').checked = row.options.sound
    $('volume').disabled = !row.options.sound
    // Not while it is being moved: the app's answer would pull it back a step.
    if (document.activeElement !== $('volume')) $('volume').value = Math.round(row.options.volume * 100)
    $('speed').value = String(row.options.speed)
    $('every').value = String(row.turns.minutes)
    $('order').value = row.turns.random ? 'random' : 'order'
    $('order').hidden = row.turns.minutes === 0
  }

  // The list.
  $('empty').hidden = now.library.length > 0
  for (const { file, missing } of now.library) {
    const { tile, picture, where } = tilesOf.get(file)
    const users = now.screens.filter(({ video }) => video && video.file === file)
    const on = users.some((screen) => screen.place === '*') ? ['all screens'] : users.map(label)
    tile.classList.toggle('used', on.length > 0)
    tile.classList.toggle('missing', missing)
    tile.disabled = missing || busy.has(place)
    where.textContent = missing ? 'File not found' : on.length ? `On ${on.join(', ').toLowerCase()}` : ''
    const address = pictures.get(file)
    if (address) {
      picture.style.backgroundImage = `url("${address}")`
      picture.textContent = ''
    }
  }

  editorUpdate()

  // The widgets of the screen chosen on their tab.
  const screen = screenOf(widgetScreen)
  for (const button of $('widgetScreens').children) button.setAttribute('aria-pressed', String(button.dataset.screen === widgetScreen))
  if (screen) {
    $('stage').style.aspectRatio = `${screen.width} / ${screen.height}`
    for (const widget of screen.widgets) {
      const { check, box, design } = parts.get(widget.kind)
      check.checked = widget.on
      box.hidden = !widget.on
      if (design) {
        // The design can be chosen while the widget is on.
        design.disabled = !widget.on
        if (document.activeElement !== design) design.value = String(widget.design)
      }
      if (dragged !== widget.kind) put(box, widget)
    }
    glass.checked = screen.glass
    // The weather's place and measure show while this screen has the weather widget.
    const weather = now.weather
    $('weatherBox').hidden = !screen.widgets.some((widget) => widget.kind === 'weather' && widget.on)
    $('weatherUnit').value = weather.fahrenheit ? 'f' : 'c'
    const letter = weather.fahrenheit ? 'F' : 'C'
    $('weatherNow').textContent = !weather.place ? 'No place is chosen yet: type a city and click Find.'
      : weather.now ? `${weather.now.place}: ${Math.round(weather.now.temperature)}°${letter}, ${weather.now.words || 'no word for this weather'}. Today ${Math.round(weather.now.high)}° / ${Math.round(weather.now.low)}°.`
        : weather.failed ? `The weather for ${weather.place} could not be fetched. It is tried again in a few minutes.`
          : `Fetching the weather for ${weather.place}\u2026`
    const any = screen.widgets.some((widget) => widget.on)
    $('stage').hidden = !any
    $('stageTip').hidden = !any
    // The small picture of the screen shows the video that plays there, when its picture is known.
    const address = screen.video && pictures.get(screen.video.file)
    $('stage').style.backgroundImage = address ? `url("${address}")` : ''
  }
}

// Asks the app how things are. It is the app that knows, because the videos go on while this window is closed.
async function refresh() {
  const { value, error } = await api.state()
  if (error) return say(error)
  now = value
  // One video over all screens shows as that. Videos on single screens show as one per screen.
  if (value.screens.some((screen) => screen.place === '*')) overAll = true
  else if (value.screens.some((screen) => screen.video)) overAll = false
  if (value.screens.length < 2) overAll = false
  if (overAll) chosen = '*'
  else if (!screenOf(chosen)) chosen = mainScreen()?.id ?? null
  if (!screenOf(widgetScreen)) widgetScreen = mainScreen()?.id ?? null

  const screens = JSON.stringify(value.screens.map(({ video, widgets, place, options, turns, ...screen }) => screen))
  if (screens !== made.screens) {
    made.screens = screens
    buildMap(value.screens)
    buildWidgetScreens(value.screens)
    fill($('changePlace'), [...value.screens.map((screen) => [screen.id, label(screen)]), ...(value.screens.length > 1 ? [['*', 'All screens together']] : [])])
  }
  const library = JSON.stringify(value.library.map(({ file }) => file))
  if (library !== made.library) {
    made.library = library
    buildLibrary(value.library)
    fill($('changeFile'), value.library.filter(({ missing }) => !missing).map(({ file, name }) => [file, name]))
  }
  const changes = JSON.stringify(value.changes) + screens
  if (changes !== made.changes) {
    made.changes = changes
    buildChanges(value.changes)
  }
  changeForm.querySelector('button').disabled = !$('changeFile').value || !$('changePlace').value
  const rules = JSON.stringify(value.rules)
  if (rules !== made.rules) {
    made.rules = rules
    buildRules(value.rules)
  }
  $('autostart').checked = value.autostart
  update()
  offerPrograms()
  if (!iconsBusy) refreshIcons()
}

// The window always opens on the wallpapers.
showTab('wallpapers')
api.onChanged(refresh)
window.addEventListener('focus', refresh)
refresh()

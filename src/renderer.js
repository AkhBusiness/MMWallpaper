const chooseBtn = document.getElementById('chooseBtn')
const message = document.getElementById('message')
let name = ''

function say(text, isError = false) {
  message.textContent = text
  message.classList.toggle('error', isError)
  message.hidden = false
}

chooseBtn.addEventListener('click', async () => {
  chooseBtn.disabled = true
  const { value, error } = await api.chooseVideo()
  chooseBtn.disabled = false
  if (error) return say(error, true)
  if (!value) return // the choice was cancelled
  name = value
  say(`Opening ${name}…`)
})

api.onWallpaper((state) => {
  if (state === 'playing') say(`Playing ${name}`)
  else if (state === 'failed') say(`Windows can't play ${name}. Try another video.`, true)
  else say('The video stopped. Choose it again.', true)
})

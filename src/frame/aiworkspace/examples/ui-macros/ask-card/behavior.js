const what = document.getElementById('what')
const errors = document.getElementById('errors')

aiws.on('dialog', (ask) => {
  what.textContent = ask.values.todo?.title ?? ask.title
  errors.textContent = Object.values(ask.errors).join('；')
  return new Promise((resolve) => {
    for (const button of document.querySelectorAll('[data-hint]')) button.onclick = () => resolve({ hint: button.dataset.hint })
    document.getElementById('cancel').onclick = () => resolve(null)
  })
})
aiws.ready()

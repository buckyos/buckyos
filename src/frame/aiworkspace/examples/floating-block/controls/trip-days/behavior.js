const dates = document.querySelectorAll('[aria-pressed]')
const plan = document.querySelector('#plan')
const note = document.querySelector('input')
for (const date of dates) date.onclick = () => {
  for (const other of dates) other.setAttribute('aria-pressed', String(other === date))
}
plan.onclick = () => {
  note.hidden = !note.hidden
  plan.setAttribute('aria-expanded', String(!note.hidden))
  for (const date of dates) date.hidden = !note.hidden
  if (!note.hidden) note.focus()
}

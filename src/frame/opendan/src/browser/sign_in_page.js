// Evaluated in a tab after a form with a password in it was sent: how many
// password fields it shows, in its open shadow roots and its frames of the
// same origin too. What is in them is not looked at.
(() => {
  let shown = 0;
  const roots = [document];
  while (roots.length) {
    const root = roots.pop();
    for (const el of root.querySelectorAll('*')) {
      if (el.shadowRoot) roots.push(el.shadowRoot);
      if (el.localName === 'iframe' || el.localName === 'frame') {
        try { if (el.contentDocument) roots.push(el.contentDocument); } catch (_) { /* another origin */ }
      } else if (el.localName === 'input' && el.type === 'password' && el.checkVisibility({ visibilityProperty: true })) {
        const rect = el.getBoundingClientRect();
        if (rect.width > 0 && rect.height > 0) shown += 1;
      }
    }
  }
  return shown;
})()

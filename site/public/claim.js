// Copy buttons on the licence pages.
document.querySelectorAll('[data-copy]').forEach((b) => {
  b.addEventListener('click', async () => {
    const t = document.getElementById(b.dataset.copy);
    try {
      await navigator.clipboard.writeText(t.value);
      b.textContent = 'Copied';
    } catch {
      t.select();
    }
  });
});

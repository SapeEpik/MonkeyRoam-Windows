// SPDX-License-Identifier: MPL-2.0
const tabs = document.querySelectorAll('[data-shot]');
const viewer = document.querySelector('dialog');
const large = viewer.querySelector('img');
for (const tab of tabs) {
  tab.addEventListener('click', () => {
    for (const other of tabs) {
      other.setAttribute('aria-pressed', String(other === tab));
      document.getElementById(other.dataset.shot).hidden = other !== tab;
    }
  });
}
for (const link of document.querySelectorAll('figure a')) {
  link.addEventListener('click', event => {
    if (!viewer.showModal || event.ctrlKey || event.metaKey || event.shiftKey) return;
    event.preventDefault();
    large.src = link.href;
    large.alt = link.querySelector('img').alt;
    viewer.showModal();
  });
}
viewer.addEventListener('click', event => {
  if (event.target !== large) viewer.close();
});

import { listen } from '@tauri-apps/api/event';

interface OverlayHighlight {
  x: number;
  y: number;
  w: number;
  h: number;
  label: string;
  color: string;
  duration_ms: number;
}

const root = document.getElementById('overlay-root') as HTMLDivElement;
let clearTimer = 0;

function renderHighlight(hl: OverlayHighlight) {
  window.clearTimeout(clearTimer);
  root.innerHTML = '';

  const dpr = window.devicePixelRatio || 1;
  const cx = hl.x / dpr;
  const cy = hl.y / dpr;
  const w = Math.max(44, (hl.w || 120) / dpr);
  const h = Math.max(32, (hl.h || 44) / dpr);
  const left = Math.max(8, cx - w / 2);
  const top = Math.max(8, cy - h / 2);

  const box = document.createElement('div');
  box.className = 'target-box';
  box.style.left = `${left}px`;
  box.style.top = `${top}px`;
  box.style.width = `${w}px`;
  box.style.height = `${h}px`;
  box.style.setProperty('--hl-color', hl.color || '#34d399');

  if (hl.label && hl.label.trim()) {
    const lbl = document.createElement('div');
    lbl.className = top < 54 ? 'target-label below' : 'target-label';
    lbl.textContent = hl.label.trim();
    box.appendChild(lbl);
  }

  root.appendChild(box);
  const dur = Math.min(6000, Math.max(400, hl.duration_ms || 2200));
  clearTimer = window.setTimeout(() => {
    root.innerHTML = '';
  }, dur);
}

void listen<OverlayHighlight>('skydive://highlight', (ev) => {
  renderHighlight(ev.payload);
});

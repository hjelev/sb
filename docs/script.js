// Copy-to-clipboard buttons
document.querySelectorAll('.copy-btn').forEach((btn) => {
  btn.addEventListener('click', async () => {
    const text = btn.getAttribute('data-copy') || '';
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      const ta = document.createElement('textarea');
      ta.value = text;
      document.body.appendChild(ta);
      ta.select();
      document.execCommand('copy');
      document.body.removeChild(ta);
    }
    const original = btn.textContent;
    btn.textContent = 'copied!';
    btn.classList.add('copied');
    setTimeout(() => {
      btn.textContent = original;
      btn.classList.remove('copied');
    }, 1400);
  });
});

// Mobile slide-in nav drawer
const navToggle = document.querySelector('.nav__toggle');
const navDrawer = document.getElementById('mobileNav');
const navBackdrop = document.getElementById('navBackdrop');

function setNav(open) {
  document.body.classList.toggle('nav-open', open);
  if (navToggle) navToggle.setAttribute('aria-expanded', String(open));
  if (navDrawer) navDrawer.setAttribute('aria-hidden', String(!open));
  if (navBackdrop) navBackdrop.hidden = !open;
}
if (navToggle) {
  navToggle.addEventListener('click', () =>
    setNav(!document.body.classList.contains('nav-open'))
  );
}
if (navBackdrop) navBackdrop.addEventListener('click', () => setNav(false));
if (navDrawer) {
  navDrawer.querySelectorAll('a').forEach((a) =>
    a.addEventListener('click', () => setNav(false))
  );
}

// Lightbox for gallery screenshots
const lightbox = document.getElementById('lightbox');
if (lightbox) {
  const lightboxImg = lightbox.querySelector('img');
  const lightboxClose = lightbox.querySelector('.lightbox__close');

  let lastTrigger = null;
  document.querySelectorAll('.gallery .shot button').forEach((btn) => {
    const img = btn.querySelector('img');
    btn.addEventListener('click', () => {
      lastTrigger = btn;
      lightboxImg.src = img.src;
      lightboxImg.alt = img.alt;
      lightbox.classList.add('open');
      lightbox.setAttribute('aria-hidden', 'false');
      lightboxClose.focus();
    });
  });

  var closeLightbox = function () {
    if (!lightbox.classList.contains('open')) return;
    lightbox.classList.remove('open');
    lightbox.setAttribute('aria-hidden', 'true');
    lightboxImg.src = '';
    if (lastTrigger) lastTrigger.focus();
  };
  lightbox.addEventListener('click', closeLightbox);
  lightboxClose.addEventListener('click', closeLightbox);
}

// Escape closes drawer and lightbox
document.addEventListener('keydown', (e) => {
  if (e.key !== 'Escape') return;
  setNav(false);
  if (lightbox) closeLightbox();
});

// Feature listing: the blue cursor row follows the pointer and stays on the
// last row you pointed at, the way sb's own selection does.
document.querySelectorAll('.listing').forEach((list) => {
  const rows = list.querySelectorAll('.listing__row');
  rows.forEach((row) =>
    row.addEventListener('mouseenter', () => {
      rows.forEach((r) => r.classList.toggle('is-current', r === row));
    })
  );
});

// Shortcuts page: search, and a keyboard built from the "File list" rows
const keyq = document.getElementById('keyq');
if (keyq) {
  const keysOf = (row) => row.dataset.keys.split(' ');
  const allRows = [...document.querySelectorAll('.keygroup li')].map((el) => ({
    el,
    keys: keysOf(el),
    text: `${el.textContent} ${el.dataset.keys}`.toLowerCase(),
    title: el.closest('.keygroup').querySelector('h3').textContent.toLowerCase(),
  }));
  const count = document.getElementById('keycount');
  const empty = document.getElementById('keysEmpty');
  const change = document.getElementById('change');
  keyq.parentElement.hidden = false;

  const search = () => {
    const q = keyq.value.trim();
    const words = q.toLowerCase().split(/\s+/);
    let found = 0;
    allRows.forEach((row) => {
      // A single character is a key, and its case matters.
      const hit = [...q].length === 1
        ? row.keys.includes(q)
        : words.every((w) => row.text.includes(w) || row.title.includes(w));
      row.el.hidden = !hit;
      if (hit) found += 1;
    });
    document.querySelectorAll('.keygroup, .keypart:not(#change)').forEach((group) => {
      group.hidden = !group.querySelector('li:not([hidden])');
    });
    change.hidden = q !== '';
    empty.hidden = found > 0;
    count.textContent = q ? `${found} of ${allRows.length}` : `${allRows.length} shortcuts`;
  };
  keyq.addEventListener('input', () => {
    search();
    // Results start at the top of the reference, wherever you were.
    const top = keyq.closest('.keys-main').getBoundingClientRect().top;
    if (top < 0) window.scrollBy({ top: top - 72, behavior: 'instant' });
  });
  search();

  // Links into the reference have to find their section.
  document.querySelectorAll('.toc a').forEach((a) =>
    a.addEventListener('click', () => {
      keyq.value = '';
      search();
    })
  );

  // US layout in quarter units: [plain, shifted, width]
  const wide = (name, width) => [name, null, width];
  const chars = (plain, shifted) => [...plain].map((c, i) => [c, shifted[i], 4]);
  const gap = (width) => [null, null, width];
  const LAYOUT = [
    [wide('Esc', 4), gap(4), ...['F1', 'F2', 'F3', 'F4'].map((k) => wide(k, 4)), gap(2),
      ...['F5', 'F6', 'F7', 'F8'].map((k) => wide(k, 4)), gap(2),
      ...['F9', 'F10', 'F11', 'F12'].map((k) => wide(k, 4)),
      gap(12)],
    [...chars('`1234567890-=', '~!@#$%^&*()_+'), wide('Backspace', 8),
      wide('Insert', 4), wide('Home', 4), wide('PgUp', 4)],
    [wide('Tab', 6), ...chars('qwertyuiop[]', 'QWERTYUIOP{}'), ['\\', '|', 6],
      wide('Delete', 4), wide('End', 4), wide('PgDn', 4)],
    [wide('Caps', 7), ...chars("asdfghjkl;'", 'ASDFGHJKL:"'), wide('Enter', 9), gap(12)],
    [wide('Shift', 9), ...chars('zxcvbnm,./', 'ZXCVBNM<>?'), wide('Shift', 11), gap(4), wide('↑', 4), gap(4)],
    [wide('Ctrl', 6), gap(9), wide('Space', 25), gap(14), wide('Ctrl', 6), wide('←', 4), wide('↓', 4), wide('→', 4)],
  ];

  const byKey = new Map();
  document.querySelectorAll('#list .keygroup li, #preview li').forEach((row) => {
    keysOf(row).forEach((key) => {
      if (!byKey.has(key)) byKey.set(key, row);
    });
  });
  const isRebindable = (key) =>
    [...byKey.get(key).querySelectorAll('kbd.re')].some((k) => k.textContent === key);

  const board = document.getElementById('board');
  board.innerHTML = `
    <p class="board__says" aria-live="polite">Click a key, or press it on your keyboard, to see what it does in the file list. Shift and Ctrl show more.</p>
    <div class="board__keys" role="group" aria-label="Keyboard, US layout"></div>`;
  const says = board.querySelector('.board__says');
  const caps = board.querySelector('.board__keys');
  let layer = '';
  let down = null;

  const nameOn = ([plain, shifted]) => {
    if (layer === 'Shift') return shifted || `Shift+${plain}`;
    if (layer === 'Ctrl') return `Ctrl+${plain.toUpperCase()}`;
    return plain;
  };
  const draw = () => {
    const focused = document.activeElement?.dataset?.cap;
    caps.textContent = '';
    LAYOUT.forEach((line, y) => {
      let x = 1;
      line.forEach((cap) => {
        // Column 61 is the space before the navigation keys.
        if (x === 61) x = 62;
        const at = `grid-area: ${y + 1} / ${x} / auto / span ${cap[2]}`;
        x += cap[2];
        if (cap[0] === null) return;
        const key = nameOn(cap);
        const b = document.createElement('button');
        b.type = 'button';
        b.className = 'cap';
        b.style.cssText = at;
        b.dataset.cap = `${cap[0]} ${x}`;
        b.textContent = (layer === 'Shift' && cap[1]) || cap[0];
        b.classList.toggle('cap--word', b.textContent.length > 1);
        const isModifier = cap[0] === 'Shift' || cap[0] === 'Ctrl';
        b.disabled = !isModifier && !byKey.has(key);
        if (isModifier) {
          b.classList.add('has');
          b.setAttribute('aria-pressed', String(layer === cap[0]));
          b.addEventListener('click', () => {
            layer = layer === cap[0] ? '' : cap[0];
            draw();
          });
        } else if (!b.disabled) {
          b.classList.add('has');
          b.classList.toggle('re', isRebindable(key));
          b.classList.toggle('is-down', key === down);
          b.addEventListener('click', () => press(key));
        }
        caps.append(b);
        if (b.dataset.cap === focused) b.focus({ preventScroll: true });
      });
    });
  };
  const press = (key) => {
    down = key;
    const row = byKey.get(key);
    says.replaceChildren(
      row.querySelector('.keys').cloneNode(true),
      row.querySelector('.does').cloneNode(true)
    );
    draw();
  };
  // Typing on the real keyboard works as well. Arrows, Space and the like
  // keep scrolling the page until you use this keyboard: by clicking it or by
  // pressing a letter. Ctrl and the function keys always belong to the browser.
  const NAMES = {
    ' ': 'Space', ArrowUp: '↑', ArrowDown: '↓', ArrowLeft: '←', ArrowRight: '→',
    PageUp: 'PgUp', PageDown: 'PgDn', Escape: 'Esc',
  };
  let trying = false;
  const boardInView = () => {
    const r = board.getBoundingClientRect();
    return r.height > 0 && r.bottom > 200 && r.top < innerHeight - 100;
  };
  addEventListener('pointerdown', (e) => { trying = board.contains(e.target); });
  addEventListener('wheel', () => { trying = false; }, { passive: true });
  document.addEventListener('keydown', (e) => {
    if (e.ctrlKey || e.metaKey || e.altKey || document.body.classList.contains('nav-open')) return;
    if (e.target.closest('input, textarea') || !boardInView()) return;
    const printed = e.key !== ' ' && [...e.key].length === 1;
    // Tab moves the focus, and Enter and Space press what has it.
    if (e.key === 'Tab') trying = false;
    if (!trying && (e.key === 'Enter' || e.key === ' ') && e.target.closest('a, button')) return;
    const name = NAMES[e.key] || e.key;
    const key = e.shiftKey && !printed ? `Shift+${name}` : name;
    if (!byKey.has(key)) return;
    if (printed) trying = true;
    // Firefox opens its quick find with "/".
    if (e.key === '/' || (trying && !/^F\d/.test(key))) e.preventDefault();
    layer = key.startsWith('Shift+') || LAYOUT.flat().some((cap) => cap[1] === key) ? 'Shift' : '';
    // The last clicked key would still look chosen.
    if (trying) document.activeElement.blur();
    press(key);
  });

  board.hidden = false;
  draw();
}

// Mark the section being read in the index
if (document.querySelector('.toc')) {
  const links = new Map(
    [...document.querySelectorAll('.toc a')].map((a) => [a.getAttribute('href').slice(1), a])
  );
  const sections = [...links.keys()].map((id) => document.getElementById(id));
  const mark = () => {
    const current = sections.filter((s) => !s.hidden && s.getBoundingClientRect().top < 170).pop();
    links.forEach((a, id) => a.classList.toggle('active', id === current?.id));
  };
  let queued = false;
  addEventListener('scroll', () => {
    if (queued) return;
    queued = true;
    requestAnimationFrame(() => { queued = false; mark(); });
  }, { passive: true });
  mark();
}

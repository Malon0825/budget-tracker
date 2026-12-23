const $ = (s, r = document) => r.querySelector(s);
const $$ = (s, r = document) => [...r.querySelectorAll(s)];
const still = matchMedia('(prefers-reduced-motion: reduce)').matches;
const peso = (n) => '₱' + Math.round(n).toLocaleString('en-PH');

// The phone: its dock switches real screens of the app.
const SCREENS = {
  home: ["Home: what’s safe, and what today looks like. Tap the phone's own tabs.", 'Home screen: ₱9,622 safe to spend until next pay'],
  insights: ['Insights: where the month went, against your targets.', 'Insights screen: spending by group and a day-by-day calendar'],
  quickadd: ['Quick add: amount, category, done. It warns you before you save.', 'Quick add screen: a keypad with a check of the day’s budget'],
  loans: ['Loans: how heavy your payments are, and when they end.', 'Loans screen: loan burden gauge and debt-free date'],
  assistant: ['Assistant: ask in English or Taglish.', 'Assistant screen: suggested questions and a question box'],
};
let front = $('#shotA'), rear = $('#shotB'), now = 'home', job = 0;
async function show(name) {
  if (name === now) return;
  now = name;
  const mine = ++job;
  $$('.taps button').forEach((b) => b.setAttribute('aria-selected', String(b.dataset.s === name)));
  $('#cap').textContent = SCREENS[name][0];
  rear.src = `site/${name}.webp`;
  try { await rear.decode(); } catch { return; }
  if (mine !== job) return;
  rear.alt = SCREENS[name][1];
  rear.removeAttribute('aria-hidden');
  rear.classList.add('on');
  front.classList.remove('on');
  front.alt = '';
  front.setAttribute('aria-hidden', 'true');
  [front, rear] = [rear, front];
}
// Quick add covers the dock in the app, so there the same spots still switch screens.
$$('.taps button').forEach((b) => b.addEventListener('click', () => show(b.dataset.s === 'quickadd' && now === 'quickadd' ? 'home' : b.dataset.s)));
addEventListener('load', () => Object.keys(SCREENS).forEach((n) => { new Image().src = `site/${n}.webp`; }));

// Tilt and light follow a mouse; touch screens keep the resting angle.
if (!still && matchMedia('(hover: hover) and (pointer: fine)').matches) {
  const phone = $('#phone'), lights = $$('.light i');
  let queued = false, x = 0, y = 0;
  addEventListener('pointermove', (e) => {
    x = e.clientX / innerWidth - 0.5;
    y = e.clientY / innerHeight - 0.5;
    if (queued) return;
    queued = true;
    requestAnimationFrame(() => {
      queued = false;
      phone.style.setProperty('--ry', `${(-9 + x * 18).toFixed(2)}deg`);
      phone.style.setProperty('--rx', `${(2 - y * 10).toFixed(2)}deg`);
      lights.forEach((l, i) => (l.style.transform = `translate(${(x * (40 + i * 26)).toFixed(1)}px,${(y * (34 + i * 20)).toFixed(1)}px)`));
    });
  }, { passive: true });
}

const fill = (r, c) => {
  r.style.setProperty('--p', `${(100 * (r.value - r.min)) / (r.max - r.min)}%`);
  if (c) r.style.setProperty('--c', c);
};

// The day's check, with the app's thresholds: up to 100% on track, to 115% watch, then over.
const BUDGET = 740, SPENT = 320, amt = $('#amt'), tank = $('#tank');
function check() {
  const add = Number(amt.value), total = SPENT + add, left = BUDGET - total;
  const s = total <= BUDGET ? 'ok' : total <= BUDGET * 1.15 ? 'watch' : 'over';
  tank.dataset.s = s;
  tank.style.setProperty('--y', `${Math.max(0, Math.min(92, (100 * total) / BUDGET))}%`);
  $('#amtOut').textContent = peso(add);
  $('#badge').textContent = { ok: '✓ On track', watch: '! Watch', over: '▲ Over' }[s];
  $('#left').textContent = peso(Math.abs(left));
  $('#leftl').textContent = left >= 0 ? 'left for today' : 'over today’s budget';
  $('#say').textContent = s === 'ok'
    ? (left ? `This fits. You’d still have ${peso(left)} for the rest of the day.` : 'This uses exactly what today has.')
    : s === 'watch' ? 'A little over. A quieter day tomorrow evens it out.' : 'This takes a bite out of the days before payday.';
  fill(amt, { ok: 'var(--ok)', watch: 'var(--watch)', over: 'var(--over)' }[s]);
}
amt.addEventListener('input', check);
$$('.quick button').forEach((b) => b.addEventListener('click', () => { amt.value = b.dataset.a; check(); }));
check();

// Payment messages turn into entries.
$$('.msg').forEach((m) => m.addEventListener('click', () => {
  $$('.msg').forEach((o) => o.setAttribute('aria-pressed', String(o === m)));
  const p = $('#parsed');
  p.classList.remove('in');
  const [, name, cat, amount] = p.children;
  name.textContent = m.dataset.n;
  cat.textContent = `${m.dataset.c} · ${m.dataset.w}`;
  amount.textContent = m.dataset.a;
  void p.offsetWidth;
  p.classList.add('in');
}));

// Extra on a debt.
const extra = $('#extra');
function debt() {
  const e = Number(extra.value), n = Math.ceil(40000 / (2000 + e));
  $('#exOut').textContent = peso(e);
  $('#free').textContent = `${n} months`;
  fill(extra);
}
extra.addEventListener('input', debt);
debt();

const ladder = $('#ladder');
$$('li', ladder).forEach((l, i) => l.style.setProperty('--i', i));
new IntersectionObserver((e, o) => { if (e.some((x) => x.isIntersecting)) { ladder.classList.add('in'); o.disconnect(); } }, { threshold: 0.3 }).observe(ladder);

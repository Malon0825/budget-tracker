<script lang="ts">
  // Home (design/Main.dc.html). Every number comes formatted from Rust (views::home);
  // this file only lays it out. The safe corridor and forecast come from the usual day
  // (views::usual_day) once there is enough history.
  import { listen } from '@tauri-apps/api/event';
  import Roll from '../components/Roll.svelte';
  import Screen from '../components/Screen.svelte';
  import { todayLabel, greeting } from '../clock';
  import { homeView, markIncomeReceived, skipIncome, paydayPlan, coachWhy, type HomeView, type PaydayPlan } from '../ipc';
  import { haptic } from '../haptics';
  import { STATUS_COLOR, STATUS_INK, HERO_BG, pct } from '../status';
  import { take, load } from '../warm';

  interface Props {
    onopentoday?: () => void;
    onsettings?: () => void;
    ongoals?: () => void;
    oninbox?: () => void;
    reload?: number;
    planEvent?: number | null;
    onplanshown?: () => void;
  }
  let { onopentoday, onsettings, ongoals, oninbox, reload = 0, planEvent = null, onplanshown }: Props = $props();

  // Fetched just before this page opened (warm.ts), so it arrives with its content.
  const first = take<HomeView>('home');
  let v = $state<HomeView | null>(first);
  let fresh = first !== null;
  // The coach's answer to "Why?" (amber/red only), cleared when the data reloads.
  let why = $state<string | null>(null);
  let error = $state('');
  let bump = $state(0);
  // Payday plan shown right after a pay is marked received (§5.2). Nothing moves by itself.
  let plan = $state<PaydayPlan | null>(null);
  $effect(() => {
    const ev = planEvent;
    if (ev) {
      paydayPlan(ev)
        .then((p) => (plan = p))
        .catch(() => {})
        .finally(() => onplanshown?.());
    }
  });

  async function received(eventId: number, amount: string) {
    try {
      await markIncomeReceived(eventId, amount);
      haptic('success');
      bump += 1;
      plan = await paydayPlan(eventId);
    } catch (e) {
      error = String(e);
      haptic('error');
    }
  }

  async function alreadyCounted(eventId: number) {
    try {
      await skipIncome(eventId);
      haptic('success');
      bump += 1;
    } catch (e) {
      error = String(e);
      haptic('error');
    }
  }

  $effect(() => {
    void reload;
    void bump;
    if (fresh) { fresh = false; return; }
    load('home', homeView)
      .then((r) => { v = r; why = null; })
      .catch((e) => (error = String(e)));
  });

  // The coach line is worded in the background (lib.rs word_coach_line); swap it in when
  // it is ready, keeping an open "Why?".
  $effect(() => {
    const un = listen('coach-line', () => {
      homeView().then((r) => (v = r)).catch(() => {});
    });
    return () => { un.then((f) => f()); };
  });

  const W = 330;
  const H = 140;
  const y = (f: number) => H - 6 - Math.min(1, Math.max(0, f)) * (H - 16);
  const x = (h: number) => (h / 15) * W;
  let line = $derived.by(() => {
    const h: HomeView | null = v;
    if (!h || h.chartPoints.length === 0) return '';
    const n = h.chartPoints.length;
    return h.chartPoints
      .map((f, i) => {
        const hx = i === n - 1 ? h.chartNowHour : i;
        return `${i === 0 ? 'M' : 'L'}${x(hx).toFixed(1)} ${y(f).toFixed(1)}`;
      })
      .join(' ');
  });
  // The usual range band (drawing only): upper edge left→right, lower edge back.
  let band = $derived.by(() => {
    const h: HomeView | null = v;
    if (!h || h.corridorHi.length !== 16) return '';
    const top = h.corridorHi.map((f, i) => `${i === 0 ? 'M' : 'L'}${x(i).toFixed(1)} ${y(f).toFixed(1)}`).join(' ');
    const bottom = h.corridorLo.map((f, i) => [i, f] as const).reverse().map(([i, f]) => `L${x(i).toFixed(1)} ${y(f).toFixed(1)}`).join(' ');
    return `${top} ${bottom} Z`;
  });
  let last = $derived.by(() => {
    const h: HomeView | null = v;
    if (!h || h.chartPoints.length === 0) return null;
    return { x: x(h.chartNowHour), y: y(h.chartPoints[h.chartPoints.length - 1]) };
  });
  let RING = 2 * Math.PI * 19;
</script>

<Screen label="Home">
  <header class="head">
    <div class="titles">
      <span class="date">{todayLabel(v ? new Date(v.nowUnix * 1000) : undefined)}</span>
      <h1>{greeting(v ? new Date(v.nowUnix * 1000) : undefined)}</h1>
    </div>
    <div class="head-actions">
      <button class="level press" aria-label="Level {v?.level ?? 0}. Open goals" onclick={ongoals}>
        <svg width="14" height="14" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M12 2l2.9 6.3 6.9.7-5.2 4.6 1.5 6.8L12 17l-6.1 3.4 1.5-6.8L2.2 9l6.9-.7z"></path></svg>Lv {v?.level ?? 0}
      </button>
      <button class="glass press round" aria-label="Auto-logged inbox{v?.pendingCount ? `, ${v.pendingCount} waiting` : ''}" onclick={() => oninbox?.()}>
        <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M6 8a6 6 0 1 1 12 0c0 7 3 8 3 8H3s3-1 3-8"></path><path d="M10.3 21a1.9 1.9 0 0 0 3.4 0"></path></svg>
        {#if v?.pendingCount}<span class="wait-n" aria-hidden="true">{v.pendingCount > 9 ? '9+' : v.pendingCount}</span>{/if}
      </button>
    </div>
  </header>

  {#if error}
    <section class="glass card"><p class="muted">Couldn't load: {error}</p></section>
  {:else if v}
    {@const hero = HERO_BG[v.status.key]}
    {#if v.payPrompt}
      {@const pp = v.payPrompt}
      <section class="glass card pay" style="box-shadow:inset 0 0 0 1px {STATUS_COLOR[pp.status.key]}55,0 10px 30px rgba(0,0,0,.35)">
        <div class="grow min0">
          <div class="pay-t" style="color:{STATUS_COLOR[pp.status.key]}">{pp.status.key === 'watch' ? '!' : '🔒'} {pp.title}</div>
          <div class="muted small">Landed already? Confirm it so the new pay period starts.</div>
        </div>
        <div class="pay-acts">
          <button class="press pay-btn" onclick={() => received(pp.eventId, pp.amountInput)}>Received {pp.amountText}</button>
          {#if pp.status.key === 'watch'}<button class="pay-skip" onclick={() => alreadyCounted(pp.eventId)}>Already counted</button>{/if}
        </div>
      </section>
    {/if}
    <section class="hero tint" style="background:{hero[0]};box-shadow:0 18px 40px {hero[1]}">
      <div aria-hidden="true" class="liquid" style="height:{pct(v.liquidBp)}">
        <div class="wave-b"></div>
        <div class="wave-a"></div>
        <div class="liquid-body"></div>
      </div>
      <div aria-hidden="true" class="shine"></div>
      <div class="rel row">
        <span class="pill" role="status"><span>{v.status.icon}</span>{v.status.word}</span>
        <span class="period">{v.periodLabel}</span>
      </div>
      <p class="lbl rel hero-lbl">Safe to spend until next pay</p>
      <div class="num rel hero-num">{#if v.hasData}<Roll text={v.safeText} />{:else}—{/if}</div>
      <div class="rel hero-sub">{v.hasData ? `≈ ${v.perDayText} a day · ${v.forecastText}` : 'Log your first expense and this fills in.'}</div>
      <div class="rel bullet">
        <div class="track">
          <div class="tint gw lq lq-dark fill" style="width:{pct(v.spentBp)}"></div>
          <div class="tick" style="left:{pct(v.expectedBp)}"></div>
        </div>
        <div class="bullet-legend"><span class="num">Spent {v.spentText}</span><span class="num">{v.expectedLabel} {v.expectedText}</span></div>
      </div>
      <div class="rel chips">
        {#if v.nextPayText}<span class="chip">{v.nextPayText}</span>{/if}
        <span class="chip chip-set"><svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.6" stroke-linecap="round" aria-hidden="true"><rect x="5" y="11" width="14" height="10" rx="2"></rect><path d="M8 11V8a4 4 0 0 1 8 0v3"></path></svg>{v.setAsideText}</span>
      </div>
    </section>

    <section class="glass card coach">
      <div class="coach-row">
        <div class="coach-orb" aria-hidden="true"></div>
        <div class="grow"><div class="coach-name">Coach</div><div class="muted small">on-device · just now</div></div>
        <span class="tint badge" class:act-once={v.status.key === 'act'} style="background:{STATUS_COLOR[v.status.key]}26;color:{STATUS_COLOR[v.status.key]}">{v.status.icon} {v.status.word}</span>
      </div>
      <p class="coach-line">{v.coachLine}</p>
      {#if why}
        <p class="coach-line why" role="status">{why}</p>
      {:else if v.status.key === 'watch' || v.status.key === 'over' || v.status.key === 'act'}
        <button class="press why-btn" onclick={() => coachWhy().then((t) => (why = t)).catch(() => {})}>Why?</button>
      {/if}
    </section>

    <div class="grid">
      <button class="press tint today-card" style="background:{STATUS_COLOR[v.todayStatus.key]};color:{STATUS_INK[v.todayStatus.key]}" onclick={() => onopentoday?.()}>
        <div class="row"><span class="today-h">{v.todayStatus.icon} Today · {v.todayStatus.word}</span><svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" aria-hidden="true"><path d="M7 17 17 7M8 7h9v9"></path></svg></div>
        <div><div class="num today-num"><Roll text={v.todayText} /></div><div class="num today-sub">{v.dayBudgetText}</div></div>
        <div class="items">
          {#each v.todayItems as it, n (n)}
            <div class="item"><span class="ellipsis">{it.label}</span><span class="num">{it.amount}</span></div>
          {/each}
        </div>
      </button>
      <div class="col">
        <div class="glass card small-card">
          <div class="ring-row">
            <svg width="46" height="46" viewBox="0 0 46 46" aria-hidden="true">
              <circle cx="23" cy="23" r="19" fill="none" stroke="rgba(255,255,255,.12)" stroke-width="5"></circle>
              <circle class="tint gd" cx="23" cy="23" r="19" fill="none" stroke={STATUS_COLOR[v.todayStatus.key]} stroke-width="5" stroke-linecap="round" stroke-dasharray="{(RING * Math.min(1, v.ringBp / 10000)).toFixed(1)} {RING.toFixed(1)}" transform="rotate(-90 23 23)"></circle>
            </svg>
            <div><div class="num left">{v.leftText}</div><div class="muted small">{v.leftLabel}</div></div>
          </div>
          <div class="week" role="img" aria-label="Last 7 days, each coloured by its status">
            {#each v.week as b, i (i)}
              <div class="tint gh {b.frac * 40 >= 14 ? 'lqv' : ''} wbar" style="height:{Math.max(8, b.frac * 40)}px;--c:{STATUS_COLOR[b.status.key]};background-color:{STATUS_COLOR[b.status.key]};box-shadow:{b.today ? '0 0 0 2px #F4F4F6' : 'none'}"></div>
            {/each}
          </div>
          <div class="week-labels">
            {#each v.week as b, i (i)}<span class:on={b.today}>{b.label}</span>{/each}
          </div>
        </div>
        <button class="glass card auto press" onclick={() => oninbox?.()}>
          <div class="auto-icon"><svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4 12a8 8 0 0 1 14-5.3M20 12a8 8 0 0 1-14 5.3"></path><path d="M18 3v4h-4M6 21v-4h4"></path></svg></div>
          <div class="min0"><div class="auto-title">{v.pendingCount ? `${v.pendingCount} to confirm` : `${v.autoCount} auto-logged`}</div><div class="muted small">{v.pendingCount ? 'Tap to check and save' : 'GCash · Maya · ShopeePay'}</div></div>
        </button>
      </div>
    </div>

    <section class="glass card chart-card">
      <div class="row">
        <div><div class="chart-title">Spending today</div><div class="muted small">{v.usualLabel}</div></div>
        <span class="live"><span class="dot"></span>LIVE</span>
      </div>
      <svg width="100%" height="140" viewBox="0 0 {W} {H}" preserveAspectRatio="none" class="chart" role="img" aria-label={v.chartLabel}>
        <defs><linearGradient id="ga" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color={STATUS_COLOR[v.todayStatus.key]} stop-opacity=".38"></stop><stop offset="1" stop-color={STATUS_COLOR[v.todayStatus.key]} stop-opacity="0"></stop></linearGradient></defs>
        {#if band}<path d={band} fill="rgba(52,211,153,.14)"></path>{/if}
        <line x1="0" x2={W} y1={y(v.chartBudgetFrac)} y2={y(v.chartBudgetFrac)} stroke="rgba(255,255,255,.4)" stroke-dasharray="4 5"></line>
        <text x="2" y={y(v.chartBudgetFrac) - 4} fill="rgba(244,244,246,.6)" font-size="9.5">{v.dayBudgetText.replace('of ', '')}</text>
        {#if line && last}
          <path class="late" d="{line} L{last.x.toFixed(1)} {H} L0 {H} Z" fill="url(#ga)"></path>
          <path class="tint draw" pathLength="1" d={line} fill="none" stroke={STATUS_COLOR[v.todayStatus.key]} stroke-width="2.6" stroke-linejoin="round" stroke-linecap="round"></path>
          {#if v.forecastEnd !== null}
            <path class="tint late" d="M{last.x.toFixed(1)} {last.y.toFixed(1)} L{W} {y(v.forecastEnd).toFixed(1)}" fill="none" stroke={STATUS_COLOR[v.todayStatus.key]} stroke-width="2" stroke-dasharray="5 5" stroke-linecap="round" opacity=".75"></path>
          {/if}
          <circle class="tint popin" cx={last.x} cy={last.y} r="5.5" fill={STATUS_COLOR[v.todayStatus.key]} stroke="#07070A" stroke-width="2"></circle>
        {/if}
      </svg>
      <div class="axis"><span>7 AM</span><span>12 NN</span><span>5 PM</span><span>10 PM</span></div>
      {#if band}
        <div class="clegend">
          <span><i class="cband"></i>Your usual range</span>
          <span><i class="cfc" style="border-top-color:{STATUS_COLOR[v.todayStatus.key]}"></i>Forecast</span>
        </div>
      {/if}
      {#if v.lastAuto}
        <button class="auto-row press" onclick={oninbox}>
          <span class="auto-tag">AUTO</span>
          <span class="ellipsis grow">{v.lastAuto}</span>
          <span class="muted small">Undo</span>
        </button>
      {/if}
    </section>

    <section class="list">
      <div class="row"><h2>Upcoming dues</h2><span class="see">See all</span></div>
      {#each v.dues as d, n (n)}
        <div class="glass due">
          <div class="due-day">{d.dayLabel}</div>
          <div class="grow min0"><div class="due-name">{d.name}</div><div class="due-note" style="color:{d.status.key === 'set' ? '#A9C2FF' : STATUS_COLOR[d.status.key]}">{d.status.key === 'set' ? '▣' : d.status.icon} {d.note}</div></div>
          <div class="num due-amt">{d.amount}</div>
        </div>
      {:else}
        <div class="glass due"><div class="muted">No dues in the next 14 days.</div></div>
      {/each}
    </section>
    <button class="glass press settings" onclick={onsettings}>
      <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><circle cx="12" cy="12" r="3"></circle><path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z"></path></svg>
      Accounts, pay and categories
    </button>
    <button class="glass press settings" onclick={oninbox}>Auto-logged inbox</button>
  {/if}
</Screen>

{#if plan}
  <div class="plan-wrap" role="dialog" aria-modal="true" aria-label={plan.title}>
    <section class="glass plan">
      <div class="plan-head"><div><p class="lbl plan-k">Payday plan</p><div class="plan-t">{plan.title}</div></div><div class="num plan-pay">{plan.payText}</div></div>
      {#each plan.lines as l, n (n)}
        <div class="plan-row">
          <span class="plan-dot" style="background:{STATUS_COLOR[l.status.key]};color:{STATUS_INK[l.status.key]}" aria-label={l.status.word}>{l.status.icon}</span>
          <div class="grow min0"><div class="plan-l">{l.label}</div><div class="plan-s">{l.sub}</div></div>
          <div class="num plan-a">{l.amount}</div>
        </div>
      {/each}
      <div class="plan-row un"><span class="grow">Unassigned</span><span class="num">{plan.unassigned}</span></div>
      <p class="plan-c"><span>Coach · </span>{plan.coach}</p>
      <button class="press plan-ok" onclick={() => (plan = null)}>Got it</button>
    </section>
  </div>
{/if}


<style>
  .head { display: flex; align-items: center; justify-content: space-between; }
  .titles { display: flex; flex-direction: column; gap: 2px; }
  .date { font-size: 13px; color: var(--ink-2); font-weight: 500; }
  h1 { margin: 0; font-size: clamp(23px, 7.2vw, 28px); font-weight: 800; letter-spacing: -0.035em; }
  h2 { margin: 0; font-size: 18px; font-weight: 700; letter-spacing: -0.02em; }
  .head-actions { display: flex; gap: 10px; align-items: center; flex: none; white-space: nowrap; }
  .level { border: 0; font-family: inherit; cursor: pointer; height: 44px; padding: 0 12px 0 10px; border-radius: 999px; display: flex; align-items: center; gap: 6px; font-size: 12.5px; font-weight: 800; background: rgba(200,242,125,.14); color: var(--win); box-shadow: inset 0 0 0 1px rgba(200,242,125,.25); }
  .wait-n { position: absolute; top: -3px; right: -3px; min-width: 19px; height: 19px; padding: 0 5px; border-radius: 999px; display: grid; place-items: center; background: var(--set); color: #07070A; font-size: 11px; font-weight: 800; }
  .round { position: relative; width: 44px; height: 44px; border-radius: 50%; border: 0; display: grid; place-items: center; cursor: pointer; }
  .rel { position: relative; }
  .row { display: flex; justify-content: space-between; align-items: center; }
  .grow { flex: 1; }
  .min0 { min-width: 0; }
  .muted { color: var(--ink-3); }
  .small { font-size: 11.5px; }
  .ellipsis { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }

  .hero { position: relative; border-radius: 26px; padding: 18px 18px 16px; overflow: hidden; }
  .liquid { position: absolute; left: 0; right: 0; bottom: 0; transition: height 1.2s var(--spring); }
  /* Plain boxes with a wave picture: an <svg> element's own transform animation runs on the main thread. */
  .wave-a, .wave-b { position: absolute; left: 0; width: 780px; height: 20px; }
  .liquid-body { position: absolute; inset: 0; background: linear-gradient(180deg, rgba(255,255,255,.09), rgba(255,255,255,.03)); }
  .wave-a { top: -19px; background: url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='195' height='20' viewBox='0 0 195 20'%3E%3Cpath d='M0 10 Q48.75 20 97.5 10 T195 10 V20 H0Z' fill='rgba(255,255,255,.09)'/%3E%3C/svg%3E"); animation: m-wave 9s linear infinite; }
  .wave-b { top: -15px; background: url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='195' height='20' viewBox='0 0 195 20'%3E%3Cpath d='M0 10 Q48.75 0 97.5 10 T195 10 V20 H0Z' fill='rgba(255,255,255,.06)'/%3E%3C/svg%3E"); animation: m-wave 14s linear infinite reverse; }
  @keyframes m-wave { to { transform: translateX(-390px); } }
  .shine { position: absolute; inset: 0; background: radial-gradient(120% 80% at 90% 0%, rgba(255,255,255,.24), transparent 55%), linear-gradient(180deg, transparent 40%, rgba(0,0,0,.2)); }
  .pill { display: flex; align-items: center; gap: 6px; font-size: 12.5px; font-weight: 800; padding: 6px 11px; border-radius: 999px; background: rgba(0,0,0,.26); }
  .period { font-size: 12px; font-weight: 600; opacity: .9; }
  .hero-lbl { margin: 16px 0 4px; color: rgba(255,255,255,.9); }
  .hero-num { font-size: 44px; font-weight: 800; line-height: 1; }
  .hero-sub { margin-top: 6px; font-size: 13px; font-weight: 600; }
  .bullet { margin-top: 16px; }
  .track { position: relative; height: 12px; border-radius: 999px; background: rgba(0,0,0,.28); }
  .fill { height: 100%; border-radius: 999px; background-color: rgba(255,255,255,.92); }
  .tick { position: absolute; top: -5px; width: 3px; height: 22px; border-radius: 2px; background: #0B0B0E; box-shadow: 0 0 0 1.5px rgba(255,255,255,.9); }
  .bullet-legend { display: flex; justify-content: space-between; font-size: 11px; font-weight: 600; margin-top: 7px; opacity: .9; }
  .chips { margin-top: 12px; display: flex; gap: 8px; flex-wrap: wrap; }
  .chip { font-size: 11.5px; font-weight: 700; padding: 6px 10px; border-radius: 999px; background: rgba(0,0,0,.24); display: flex; align-items: center; gap: 5px; }
  .chip-set { background: rgba(122,162,255,.3); }

  .card { border-radius: 24px; padding: 14px 16px; }
  .settings { align-self: center; display: flex; align-items: center; gap: 8px; height: 40px; padding: 0 14px; border: 0; border-radius: 999px; color: var(--ink-2); font: inherit; font-size: 12.5px; font-weight: 700; cursor: pointer; }
  .pay { display: flex; align-items: center; gap: 12px; }
  .pay-t { font-size: 13.5px; font-weight: 800; }
  .pay-acts { flex: none; display: flex; flex-direction: column; align-items: center; }
  .pay-skip { min-height: 36px; padding: 0 10px; border: 0; background: none; color: var(--ink-2); font: inherit; font-size: 12px; font-weight: 700; cursor: pointer; }
  .pay-btn { flex: none; height: 40px; padding: 0 14px; border: 0; border-radius: 999px; background: var(--action); color: #fff; font-size: 12.5px; font-weight: 800; cursor: pointer; }
  .coach { box-shadow: inset 0 0 0 1px rgba(139,123,255,.28), 0 10px 30px rgba(0,0,0,.35); }
  .coach-row { display: flex; align-items: center; gap: 10px; }
  .coach-orb { width: 30px; height: 30px; border-radius: 50%; flex: none; }
  .coach-name { font-size: 13.5px; font-weight: 800; color: var(--coach-soft); }
  .badge { font-size: 11px; font-weight: 800; padding: 5px 9px; border-radius: 999px; }
  .coach-line { margin: 10px 0 0; font-size: 14px; line-height: 1.5; font-weight: 500; }
  .why { color: var(--ink-2); animation: dlg-in .3s cubic-bezier(.05,.7,.1,1) backwards; transform-origin: 0 50%; }
  .why-btn { margin-top: 10px; display: inline-flex; align-items: center; min-height: 36px; padding: 0 14px; border: 0; border-radius: 999px; background: rgba(139,123,255,.16); color: var(--coach-soft); font: inherit; font-size: 12.5px; font-weight: 800; cursor: pointer; }

  .grid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 12px; }
  .today-card { border: 0; border-radius: 24px; padding: 16px; display: flex; flex-direction: column; gap: 10px; text-align: left; font: inherit; cursor: pointer; }
  .today-h { font-size: 13px; font-weight: 800; }
  .today-num { font-size: 30px; font-weight: 800; line-height: 1; }
  .today-sub { font-size: 11.5px; font-weight: 700; opacity: .75; margin-top: 3px; }
  .items { display: flex; flex-direction: column; gap: 6px; font-size: 12px; font-weight: 600; }
  .item { display: flex; justify-content: space-between; gap: 6px; }
  .col { display: flex; flex-direction: column; gap: 12px; }
  .small-card { padding: 14px; display: flex; flex-direction: column; gap: 10px; }
  .ring-row { display: flex; align-items: center; gap: 10px; }
  .left { font-size: 18px; font-weight: 800; }
  .week { display: flex; align-items: flex-end; gap: 5px; height: 40px; }
  .wbar { flex: 1; border-radius: 6px; }
  .week-labels { display: flex; gap: 5px; font-size: 9.5px; color: var(--ink-3); text-align: center; }
  .week-labels span { flex: 1; }
  .week-labels .on { color: var(--ink); font-weight: 800; }
  .auto { width: 100%; border: 0; color: inherit; font: inherit; text-align: left; cursor: pointer; padding: 12px 14px; display: flex; align-items: center; gap: 10px; }
  .auto-icon { width: 36px; height: 36px; border-radius: 12px; background: rgba(122,162,255,.16); color: var(--set-soft); display: grid; place-items: center; flex: none; }
  .auto-title { font-size: 13px; font-weight: 700; }

  .chart-card { padding: 16px; }
  .chart-title { font-size: 15px; font-weight: 700; }
  .live { display: flex; align-items: center; gap: 6px; font-size: 11px; font-weight: 700; color: var(--coach-soft); padding: 5px 9px; border-radius: 999px; background: rgba(139,123,255,.14); }
  .live .dot { width: 7px; height: 7px; border-radius: 50%; background: var(--coach); }
  .chart { margin-top: 10px; display: block; }
  .axis { display: flex; justify-content: space-between; font-size: 11px; color: rgba(244,244,246,.6); margin-top: 4px; }
  .auto-row { width: 100%; border: 0; color: inherit; font-family: inherit; text-align: left; cursor: pointer; margin-top: 12px; display: flex; align-items: center; gap: 10px; padding: 10px 12px; border-radius: 16px; background: rgba(255,255,255,.05); font-size: 12.5px; font-weight: 600; }
  .auto-tag { font-size: 10px; font-weight: 800; padding: 3px 7px; border-radius: 6px; background: rgba(122,162,255,.18); color: var(--set-soft); flex: none; }

  .list { display: flex; flex-direction: column; gap: 10px; }
  .see { font-size: 13px; font-weight: 600; color: rgba(244,244,246,.75); }
  .due { border-radius: 20px; padding: 14px; display: flex; align-items: center; gap: 12px; }
  .due-day { width: 44px; height: 44px; border-radius: 14px; display: grid; place-items: center; text-align: center; font-size: 10.5px; font-weight: 800; line-height: 1.15; white-space: pre-line; background: rgba(255,255,255,.07); flex: none; }
  .due-name { font-size: 14px; font-weight: 700; }
  .due-note { font-size: 11.5px; font-weight: 700; margin-top: 2px; }
  .due-amt { font-size: 15px; font-weight: 800; }
  @media (prefers-reduced-motion: reduce) { .wave-a, .wave-b { animation: none; } .liquid { transition: none; } }
  .plan-wrap { position: fixed; inset: 0 0 var(--kbh, 0px); z-index: 40; background: rgba(7,7,10,.8); animation: dlg-scrim .3s cubic-bezier(.2,0,0,1) backwards; display: flex; align-items: flex-end; padding: 0 12px calc(var(--sab) + 12px); }
  .plan { width: 100%; border-radius: 26px; padding: 18px; display: flex; flex-direction: column; gap: 10px; background: #15151b; animation: dlg-in .45s var(--spring) backwards; transform-origin: 50% 100%; }
  .plan-head { display: flex; justify-content: space-between; align-items: flex-end; }
  .plan-k { margin: 0; color: var(--ink-2); }
  .plan-t { font-size: 18px; font-weight: 800; }
  .plan-pay { font-size: 22px; font-weight: 800; }
  .plan-row { display: flex; align-items: center; gap: 10px; }
  .plan-dot { width: 24px; height: 24px; border-radius: 8px; display: grid; place-items: center; font-size: 11px; font-weight: 900; flex: none; }
  .plan-l { font-size: 14px; font-weight: 700; }
  .plan-s { font-size: 11.5px; color: var(--ink-3); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .plan-a { font-size: 14.5px; font-weight: 800; }
  .plan-row.un { font-size: 12.5px; color: var(--ink-2); border-top: 1px solid rgba(255,255,255,.08); padding-top: 8px; }
  .plan-c { margin: 0; font-size: 12.5px; line-height: 1.45; }
  .plan-c span { color: var(--coach-soft); font-weight: 800; }
  .plan-ok { height: 48px; border: 0; border-radius: 16px; background: var(--action); color: #fff; font: inherit; font-size: 15px; font-weight: 800; cursor: pointer; }
  @media (prefers-reduced-motion: reduce) { .plan, .plan-wrap, .why { animation: none; } }
  .clegend { display: flex; gap: 12px; font-size: 11px; color: rgba(244,244,246,.7); margin-top: 8px; }
  .clegend span { display: flex; align-items: center; gap: 5px; }
  .cband { width: 14px; height: 8px; border-radius: 3px; background: rgba(52,211,153,.3); }
  .cfc { width: 14px; height: 0; border-top: 2px dashed; }
</style>

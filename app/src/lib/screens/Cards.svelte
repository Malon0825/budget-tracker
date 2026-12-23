<script lang="ts">
  // Cards (design/Cards.dc.html), inside the Loans tab. Balances, utilization and the
  // "If you pay…" outcomes and the 3-year minimum-payment-trap paths come from Rust
  // (views::cards, core cards::simulate); the frontend only draws them.
  import { cardsView, addStatement, addCard, type CardsView, type CardInput } from '../ipc';
  import { haptic } from '../haptics';
  import { STATUS_COLOR, pct } from '../status';
  import { take, load } from '../warm';

  // Fetched just before this page opened (warm.ts), so it arrives with its content.
  const first = take<CardsView>('cards');
  let v = $state<CardsView | null>(first);
  let fresh = first !== null;
  let error = $state('');
  let tick = $state(0);
  let stmt = $state<{ balanceText: string; minimumText: string } | null>(null);
  async function saveStatement(cardId: number) {
    const s = stmt;
    if (!s) return;
    try {
      await addStatement(cardId, s.balanceText, s.minimumText);
      haptic('success');
      stmt = null;
      tick += 1;
    } catch (e) {
      error = String(e).replace(/^invalid input: /, '');
      haptic('error');
    }
  }
  let adding = $state<CardInput | null>(null);
  let formError = $state('');
  const newCard = (): CardInput => ({ issuer: '', lastDigits: '', limitText: '', statementDay: 10, dueDay: 30, balanceText: '' });
  async function saveCard() {
    if (!adding) return;
    formError = '';
    try {
      await addCard({ ...adding, lastDigits: adding.lastDigits?.trim() || null });
      haptic('success');
      adding = null;
      ci = v?.cards.length ?? 0;
      tick += 1;
    } catch (e) {
      formError = String(e).replace(/^invalid input: /, '');
      haptic('error');
    }
  }
  let ci = $state(0);
  let oi = $state(1);
  $effect(() => {
    void tick;
    if (fresh) { fresh = false; return; }
    load('cards', cardsView)
      .then((r) => (v = r))
      .catch((e) => (error = String(e)));
  });
  const TILE = ['linear-gradient(135deg,#FF4D8D,#9B2BD6)', 'linear-gradient(135deg,#6D4CFF,#2D7BD6)', 'linear-gradient(135deg,#0A7F58,#22408F)'];
  let card = $derived(v ? v.cards[Math.min(ci, v.cards.length - 1)] : null);
  // Drawing only: balance paths come as basis points of today's balance.
  function path(bp: number[]): string {
    return bp.map((b, i) => `${i ? 'L' : 'M'}${((i * 322) / 36).toFixed(1)} ${(118 - (Math.min(b, 10200) / 10200) * 108).toFixed(1)}`).join(' ');
  }
</script>

{#if error}
  <section class="glass card"><p class="muted">Couldn't load: {error}</p></section>
{:else if v}
  <section class="glass card">
    <div class="row">
      <div><p class="lbl muted m0">Owed on cards</p><div class="num big">{v.totalOwed}</div></div>
      {#if v.interest}<div class="right"><p class="lbl muted m0">{v.interestLabel}</p><div class="num int">{v.interest}</div></div>{/if}
    </div>
    <div class="track"><div class="gw glide lq fill" style="width:{pct(v.utilBp)};background:{STATUS_COLOR[v.utilStatus.key]}"></div></div>
    <div class="under">
      <span><b style="color:{STATUS_COLOR[v.utilStatus.key]}">{v.utilStatus.icon}</b> {v.limitText}</span>
      <span>{#each v.counts as c, n (n)}{n ? ' · ' : ''}<b style="color:{STATUS_COLOR[c.status.key]}">{c.status.icon} {c.text}</b>{/each}</span>
    </div>
  </section>

  {#if v.cards.length === 0}
    <section class="glass card"><p class="muted">No cards yet. Add one to see its due date and what the minimum really costs.</p></section>
  {:else}
    <div class="tiles" role="radiogroup" aria-label="Card">
      {#each v.cards as c, i (c.id)}
        <button role="radio" aria-checked={ci === i} class="press tile lqcard" style="background:{TILE[i % TILE.length]};box-shadow:{ci === i ? '0 0 0 2px #F4F4F6, 0 12px 28px rgba(0,0,0,.45)' : '0 8px 20px rgba(0,0,0,.35)'}" onclick={() => (ci = i)}>
          <span aria-hidden="true" class="tshine"></span>
          <span class="ttop"><span class="tname">{c.name}</span><span aria-hidden="true" class="tchip"></span></span>
          <span class="rel"><span class="num tbal">{c.balance}</span><span class="tdig">{[c.digits, c.dueShort && `due ${c.dueShort}`].filter(Boolean).join(' · ')}</span></span>
        </button>
      {/each}
    </div>

    {#if card}
      <section class="glass card">
        <div class="row">
          <div class="min0"><div class="t">{card.name} {card.digits}</div><div class="muted s">{card.statementLine} · {card.limitLine}</div></div>
          <span class="badge" style="background:{STATUS_COLOR[card.lastStatus.key]}29;color:{STATUS_COLOR[card.lastStatus.key]}">{card.lastStatus.icon} Last: {card.lastWord}</span>
        </div>
        <div class="three">
          <div><p class="lbl muted m0">Statement</p><div class="num v3">{card.balance}</div></div>
          <div><p class="lbl muted m0">Minimum</p><div class="num v3">{card.minimum}</div></div>
          <div><p class="lbl muted m0">Due in</p><div class="num v3">{card.dueIn || '—'}</div></div>
        </div>
        {#if stmt}
          <div class="sform">
            <label>Statement balance ₱<input inputmode="decimal" bind:value={stmt.balanceText} /></label>
            <label>Minimum ₱<input inputmode="decimal" placeholder="card's rule" bind:value={stmt.minimumText} /></label>
          </div>
          <div class="sbtns">
            <button class="press sghost" onclick={() => (stmt = null)}>Cancel</button>
            <button class="press scta" onclick={() => saveStatement(card.id)}>Save statement</button>
          </div>
        {:else}
          <button class="press snew" onclick={() => (stmt = { balanceText: '', minimumText: '' })}>+ New statement</button>
        {/if}
        {#each card.installments as ins, n (n)}
          <div class="inst">
            <div class="imono">{ins.mono}</div>
            <div class="grow min0"><div class="iname">{ins.name}</div><div class="isub">{ins.sub}</div></div>
            <div class="num iamt">{ins.amount}</div>
          </div>
        {/each}
      </section>

      {@const pick = card.options[Math.min(oi, card.options.length - 1)]}
      {@const mn = card.options[0]}
      <section class="glass card">
        <div class="t">If you pay…</div>
        <div class="muted s">Every month, at 3% a month, with no new charges</div>
        <div class="opts" role="radiogroup" aria-label="Monthly payment">
          {#each card.options as o, i (i)}
            <button role="radio" aria-checked={oi === i} class="press opt" class:lq={oi === i} class:sel={oi === i} onclick={() => (oi = i)}>{o.label}</button>
          {/each}
        </div>
        <svg class="chart" width="322" height="128" viewBox="0 0 322 128" role="img" aria-label="Balance over 3 years. Minimum only: {mn.timeText}. {pick.name}: {pick.timeText}.">
          <line x1="0" y1="118" x2="322" y2="118" stroke="rgba(255,255,255,.12)"></line>
          <line x1="0" y1="10" x2="322" y2="10" stroke="rgba(255,255,255,.06)" stroke-dasharray="3 4"></line>
          <path d={path(mn.pathBp)} fill="none" stroke="#FF5C5C" stroke-width="2.5" stroke-linecap="round" stroke-dasharray="5 5" opacity=".85"></path>
          <path class="draw" pathLength="1" d={path(pick.pathBp)} fill="none" stroke="#C8F27D" stroke-width="3" stroke-linecap="round" stroke-linejoin="round"></path>
          <text x="0" y="8" fill="rgba(244,244,246,.5)" font-size="9.5">{card.balance}</text>
          <text x="322" y="127" fill="rgba(244,244,246,.5)" font-size="9.5" text-anchor="end">3 years</text>
        </svg>
        <div class="legend2">
          <span><i class="dash"></i>Minimum only</span>
          <span><i class="solid"></i>{pick.name}</span>
        </div>
        <div class="tiles2">
          <div class="t2 bad"><p class="lbl">▲ Minimum only</p><div class="num tt">{mn.timeText}</div><div class="num ti">{mn.interestText} interest</div></div>
          <div class="t2 good"><p class="lbl">{pick.name}</p><div class="num tt">{pick.timeText}</div><div class="num ti">{pick.interestText} interest</div></div>
        </div>
        <p class="outcome">{pick.outcome}</p>
      </section>
    {/if}

    {#if v.ranks.length > 1}
      <section class="glass card">
        <div class="row"><div class="t">Costliest first</div><span class="l4">Level 4 order</span></div>
        <div class="muted s">Where extra money goes when you reach Debt attack</div>
        {#each v.ranks as r, n (n)}
          <div class="rank">
            <div class="num rn" style="background:{STATUS_COLOR[r.status.key]}29;color:{STATUS_COLOR[r.status.key]}">{n + 1}</div>
            <div class="grow min0"><div class="rname">{r.name}</div><div class="muted rs">{r.sub}</div></div>
            <div class="right"><div class="num rname" style="color:{STATUS_COLOR[r.status.key]}">{r.rate}</div><div class="muted rs">a month</div></div>
          </div>
        {/each}
      </section>
    {/if}
  {/if}

  {#if adding}
    <section class="glass card addform">
      <input class="namein" aria-label="Bank" placeholder="Bank (e.g. BPI)" bind:value={adding.issuer} />
      <div class="sform three3">
        <label>Last digits<input inputmode="numeric" maxlength="4" bind:value={adding.lastDigits} /></label>
        <label>Limit ₱<input inputmode="decimal" bind:value={adding.limitText} /></label>
        <label>Statement ₱<input inputmode="decimal" placeholder="0" bind:value={adding.balanceText} /></label>
        <label>Statement day<input type="number" min="1" max="31" bind:value={adding.statementDay} /></label>
        <label>Due day<input type="number" min="1" max="31" bind:value={adding.dueDay} /></label>
      </div>
      {#if formError}<p class="err" role="alert">{formError}</p>{/if}
      <div class="sbtns">
        <button class="press sghost" onclick={() => { adding = null; formError = ''; }}>Cancel</button>
        <button class="press scta" onclick={saveCard}>Add card</button>
      </div>
    </section>
  {:else}
    <button class="press addbtn" onclick={() => (adding = newCard())}>+ Add a card</button>
  {/if}
{/if}

<style>
  .card { border-radius: 26px; padding: 16px 18px; }
  .row { display: flex; justify-content: space-between; align-items: center; gap: 8px; }
  .muted { color: var(--ink-3); }
  .s { font-size: 12px; }
  .t { font-size: 15px; font-weight: 800; }
  .m0 { margin: 0; }
  .right { text-align: right; flex: none; }
  .rel { position: relative; }
  .int { font-size: 20px; font-weight: 800; margin-top: 6px; color: #FF5C5C; }
  .under { display: flex; justify-content: space-between; gap: 8px; flex-wrap: wrap; font-size: 11.5px; color: rgba(244,244,246,.7); margin-top: 7px; }
  .under b { font-weight: 800; }
  .three { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 8px; margin-top: 14px; }
  .three .lbl { font-size: 10px; }
  .v3 { font-size: 16px; font-weight: 800; margin-top: 3px; }
  .l4 { font-size: 11px; font-weight: 700; padding: 5px 9px; border-radius: 999px; background: rgba(255,255,255,.07); color: rgba(244,244,246,.7); white-space: nowrap; }
  .rank { display: flex; align-items: center; gap: 12px; padding: 10px 0; border-bottom: 1px solid rgba(255,255,255,.07); }
  .rank:last-child { border-bottom: 0; padding-bottom: 0; }
  .rn { width: 26px; height: 26px; border-radius: 50%; display: grid; place-items: center; font-size: 12px; font-weight: 800; flex: none; }
  .rname { font-size: 13.5px; font-weight: 700; }
  .rs { font-size: 11.5px; }
  .big { font-size: 32px; font-weight: 800; line-height: 1.1; }
  .badge { font-size: 11.5px; font-weight: 800; padding: 6px 10px; border-radius: 999px; white-space: nowrap; }
  .track { height: 10px; border-radius: 999px; background: rgba(255,255,255,.08); margin-top: 12px; overflow: hidden; }
  .fill { height: 100%; border-radius: 999px; }
  .tiles { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 10px; }
  .tile { position: relative; overflow: hidden; height: 118px; border: 0; border-radius: 20px; padding: 12px; font: inherit; color: #fff; display: flex; flex-direction: column; align-items: flex-start; justify-content: space-between; text-align: left; cursor: pointer; }
  .tshine { position: absolute; inset: 0; background: radial-gradient(90% 70% at 100% 0%, rgba(255,255,255,.25), transparent 60%); }
  .ttop { position: relative; width: 100%; display: flex; justify-content: space-between; align-items: center; gap: 6px; }
  .tchip { width: 26px; height: 18px; border-radius: 5px; flex: none; background: linear-gradient(135deg, #F7D58B, #C9A04E); }
  .tname { font-size: 12.5px; font-weight: 800; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .tbal { display: block; font-size: 19px; font-weight: 800; }
  .tdig { display: block; font-size: 11px; font-weight: 600; opacity: .9; }
  .opts { display: flex; gap: 6px; margin-top: 10px; }
  .opt { flex: 1 1 auto; padding: 0 8px; white-space: nowrap; height: 38px; border: 0; border-radius: 999px; font-size: 12.5px; font-weight: 800; background: rgba(255,255,255,.07); color: var(--ink); cursor: pointer; }
  .opt.sel { background: var(--win); color: #11140A; }
  .chart { display: block; margin-top: 14px; width: 100%; height: auto; }
  .draw { stroke-dasharray: 1 1; animation: draw 1.2s var(--e-in) .3s backwards; }
  @keyframes draw { from { stroke-dashoffset: 1; } }
  .legend2 { display: flex; gap: 14px; font-size: 11.5px; color: rgba(244,244,246,.75); margin-top: 4px; }
  .legend2 span { display: flex; align-items: center; gap: 6px; }
  .dash { width: 14px; height: 0; border-top: 2.5px dashed #FF5C5C; }
  .solid { width: 14px; height: 3px; border-radius: 2px; background: #C8F27D; }
  .tiles2 { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 10px; margin-top: 12px; }
  .t2 { padding: 12px; border-radius: 16px; }
  .t2 .lbl { margin: 0; font-size: 10px; }
  .t2.bad { background: rgba(255,92,92,.1); }
  .t2.bad .lbl { color: #FF8A8A; }
  .t2.good { background: rgba(200,242,125,.1); }
  .t2.good .lbl { color: var(--win); }
  .tt { font-size: 17px; font-weight: 800; margin-top: 4px; }
  .ti { font-size: 12px; color: rgba(244,244,246,.7); }
  @media (prefers-reduced-motion: reduce) { .draw { animation: none; } }
  .inst { display: flex; align-items: center; gap: 10px; margin-top: 14px; padding: 10px 12px; border-radius: 14px; background: rgba(255,255,255,.05); }
  .imono { width: 32px; height: 32px; border-radius: 10px; background: rgba(139,123,255,.18); color: #B3A4FF; display: grid; place-items: center; flex: none; font-size: 13px; font-weight: 800; }
  .grow { flex: 1; }
  .min0 { min-width: 0; }
  .iname { font-size: 13px; font-weight: 700; }
  .isub { font-size: 11.5px; color: rgba(244,244,246,.62); }
  .iamt { font-size: 13px; font-weight: 800; }
  .snew { margin-top: 12px; height: 36px; padding: 0 12px; border: 0; border-radius: 12px; background: rgba(255,255,255,.07); color: var(--ink); font: inherit; font-size: 12.5px; font-weight: 800; cursor: pointer; }
  .sform { display: grid; grid-template-columns: 1fr 1fr; gap: 8px; margin-top: 12px; }
  .sform.three3 { grid-template-columns: repeat(3, minmax(0, 1fr)); margin-top: 9px; align-items: end; }
  .namein { width: 100%; height: 40px; border: 0; border-radius: 12px; padding: 0 10px; background: rgba(255,255,255,.07); color: var(--ink); font: inherit; font-size: 15px; font-weight: 800; }
  .addbtn { height: 46px; border: 1.5px dashed rgba(255,255,255,.18); border-radius: 18px; background: none; color: var(--ink); font: inherit; font-size: 13px; font-weight: 800; cursor: pointer; }
  .err { margin: 9px 0 0; font-size: 12.5px; color: var(--over); }
  .sform label { display: flex; flex-direction: column; gap: 4px; font-size: 11px; font-weight: 700; color: var(--ink-2); }
  .sform input { height: 40px; border: 0; border-radius: 12px; padding: 0 10px; background: rgba(255,255,255,.07); color: var(--ink); font: inherit; font-size: 14px; font-weight: 700; min-width: 0; }
  .sbtns { display: flex; gap: 8px; justify-content: flex-end; margin-top: 8px; }
  .sghost { height: 38px; padding: 0 12px; border: 0; border-radius: 12px; background: rgba(255,255,255,.07); color: var(--ink); font: inherit; font-size: 12.5px; font-weight: 800; cursor: pointer; }
  .scta { height: 38px; padding: 0 14px; border: 0; border-radius: 12px; background: var(--action); color: #fff; font: inherit; font-size: 12.5px; font-weight: 800; cursor: pointer; }
  .outcome { margin: 12px 0 0; font-size: 13px; line-height: 1.5; color: rgba(244,244,246,.9); }
</style>

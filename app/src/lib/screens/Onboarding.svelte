<script lang="ts">
  // First-launch onboarding (PLAN §11): pay, accounts, cards and loans, motorcycle and
  // essentials. No design file exists for it, so it is built from the same tokens and
  // components. Amounts stay as typed text; Rust parses and checks them when saved.
  import appIcon from '../../assets/app-icon.webp';
  import { finishOnboarding, loadDemoData, appInfo, type OnboardingInput, type LoanInput } from '../ipc';
  import { haptic } from '../haptics';

  interface Props {
    ondone: () => void;
    onrestore?: () => void;
    /** Shared with the shell, so Android's back goes to the step before. */
    step?: number;
  }
  let { ondone, onrestore, step = $bindable(0) }: Props = $props();

  const STEPS = ['Welcome', 'Pay', 'Accounts', 'Cards', 'Loans', 'Motorcycle', 'Done'];
  let error = $state('');
  let saving = $state(false);
  let debug = $state(false);
  appInfo().then((i) => (debug = i.debug)).catch(() => {});

  // Pay (§2.1): two payrolls by default, an optional incentive.
  let twoPayrolls = $state(true);
  let p1 = $state({ startDay: 2, endDay: 3, amountText: '' });
  let p2 = $state({ startDay: 17, endDay: 18, amountText: '' });
  let hasIncentive = $state(false);
  let inc = $state({ startDay: 8, endDay: 10, amountText: '' });

  // Accounts (§7): pay lands in the first one.
  type Acc = { name: string; kind: string; balanceText: string; purpose: string; insured: boolean };
  let accounts = $state<Acc[]>([
    { name: 'Payroll account', kind: 'bank', balanceText: '', purpose: 'spending', insured: true },
    { name: 'GCash', kind: 'ewallet', balanceText: '', purpose: 'spending', insured: false },
    { name: 'Cash on hand', kind: 'cash', balanceText: '', purpose: 'spending', insured: false },
  ]);
  let payrollAccount = $state(0);
  const KINDS: [string, string][] = [['bank', 'Bank'], ['ewallet', 'E-wallet'], ['cash', 'Cash'], ['savings', 'Savings']];
  const PURPOSES: [string, string][] = [['spending', 'Spending'], ['bills', 'Bills'], ['emergency', 'Emergency fund'], ['goal', 'Goal']];

  type Card = { issuer: string; lastDigits: string; limitText: string; statementDay: number; dueDay: number; balanceText: string };
  let cards = $state<Card[]>([]);

  const newLoan = (): LoanInput => ({ kind: 'cash', lender: '', purpose: '', installmentText: '', frequency: 'monthly', dueDay: 15, term: 12, left: 12 });
  let loans = $state<LoanInput[]>([]);
  const LOAN_KINDS: [string, string][] = [['cash', 'Cash loan'], ['product', 'Product loan'], ['bnpl', 'PayLater']];

  let moto = $state<'none' | 'paid' | 'installment'>('none');
  let motoLoan = $state<LoanInput>({ ...newLoan(), kind: 'product', lender: '', term: 36, left: 36, dueDay: 5 });
  let essentialsText = $state('');

  let emergencyInWallet = $derived(accounts.some((a) => a.purpose === 'emergency' && (a.kind === 'ewallet' || a.kind === 'cash')));
  let hasEmergency = $derived(accounts.some((a) => a.purpose === 'emergency'));

  /** What stops this step, in words; Rust checks everything again when it saves. */
  function problem(): string {
    const day = (d: number | null) => typeof d === 'number' && Number.isInteger(d) && d >= 1 && d <= 31;
    const badLoan = (l: LoanInput) =>
      !l.lender.trim() ? 'Enter who the loan is from.'
      : !l.installmentText.trim() ? `Enter the installment for ${l.lender.trim()}.`
      : !day(l.dueDay) ? 'The due day is a day from 1 to 31.'
      : !(l.term >= 1 && l.left >= 1 && l.left <= l.term) ? 'Payments still to pay must be between 1 and the total.' : '';
    if (step === 1) {
      const pays = [p1, ...(twoPayrolls ? [p2] : []), ...(hasIncentive ? [inc] : [])];
      if (pays.some((p) => !day(p.startDay) || !day(p.endDay))) return 'Paydays are days from 1 to 31.';
      if ((twoPayrolls ? [p1, p2] : [p1]).some((p) => !p.amountText.trim())) return 'Enter about how much each payroll is. A rough number is fine.';
    }
    if (step === 2 && accounts.some((a) => !a.name.trim())) return 'Every account needs a name.';
    if (step === 3) {
      if (cards.some((c) => !c.issuer.trim())) return 'Enter the card\u2019s bank, or remove the card.';
      if (cards.some((c) => !day(c.statementDay) || !day(c.dueDay))) return 'Statement and due days are days from 1 to 31.';
    }
    if (step === 4) return loans.map(badLoan).find(Boolean) ?? '';
    if (step === 5 && moto === 'installment') return badLoan(motoLoan);
    return '';
  }

  function next() {
    error = problem();
    if (error) { haptic('error'); return; }
    if (step < STEPS.length - 1) step += 1;
  }
  function back() {
    error = '';
    if (step > 0) step -= 1;
  }
  // Each step starts at its top, without the last one's message.
  $effect(() => { void step; error = ''; });

  async function finish() {
    if (saving) return;
    saving = true;
    error = '';
    const input: OnboardingInput = {
      payrolls: twoPayrolls ? [p1, p2] : [p1],
      incentive: hasIncentive ? inc : null,
      accounts: accounts.map((a) => ({ ...a, name: a.name.trim() })),
      payrollAccount,
      cards: cards.map((c) => ({ ...c, lastDigits: c.lastDigits.trim() || null })),
      loans,
      motorcycle: moto,
      motorcycleLoan: moto === 'installment' ? motoLoan : null,
      essentialsText,
    };
    try {
      await finishOnboarding(input);
      haptic('success');
      ondone();
    } catch (e) {
      error = String(e).replace(/^invalid input: /, '');
      haptic('error');
      saving = false;
    }
  }

  async function demo() {
    try {
      await loadDemoData();
      ondone();
    } catch (e) {
      error = String(e);
    }
  }

  function removeAt<T>(list: T[], i: number): T[] {
    return list.filter((_, j) => j !== i);
  }
</script>

<div class="wrap" role="dialog" aria-modal="true" aria-label="Set up">
  <div class="page">
    {#if step > 0}
      <header class="head">
        <button class="glass press round" aria-label="Back" onclick={back}>
          <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M15 5l-7 7 7 7"></path></svg>
        </button>
        <div class="dots" aria-label="Step {step} of {STEPS.length - 1}">
          {#each STEPS.slice(1) as s, i (s)}<span class="d" class:on={i < step}></span>{/each}
        </div>
        <span class="round" aria-hidden="true"></span>
      </header>
    {/if}

    {#key step}
    <div class="body enter">
    {#if step === 0}
      <div class="hero">
        <img class="mark" src={appIcon} alt="" width="96" height="96" />
        <h1>Let's set up your money map</h1>
        <p class="sub">Rough numbers are fine. The app learns the real ones from what you log, and everything stays on this phone.</p>
        <ul class="what">
          <li>When you get paid, and about how much</li>
          <li>Where your money sits</li>
          <li>Cards, loans and PayLater you're paying</li>
          <li>Your motorcycle and monthly essentials</li>
        </ul>
        <button class="press restore" onclick={onrestore}>I have a backup to restore</button>
      </div>
    {:else if step === 1}
      <h2>When do you get paid?</h2>
      <p class="sub">The payday window from your payslip. If it lands on a weekend, the app expects it the banking day before.</p>
      <div class="seg" role="radiogroup" aria-label="Payrolls a month">
        <button role="radio" aria-checked={!twoPayrolls} class="press" class:sel={!twoPayrolls} onclick={() => (twoPayrolls = false)}>Once a month</button>
        <button role="radio" aria-checked={twoPayrolls} class="press" class:sel={twoPayrolls} onclick={() => (twoPayrolls = true)}>Twice a month</button>
      </div>
      {#each twoPayrolls ? [p1, p2] : [p1] as p, i (i)}
        <section class="glass card">
          <div class="ct">{twoPayrolls ? (i === 0 ? '1st payroll' : '2nd payroll') : 'Payroll'}</div>
          <div class="grid3">
            <label>Day from<input type="number" min="1" max="31" bind:value={p.startDay} /></label>
            <label>to<input type="number" min="1" max="31" bind:value={p.endDay} /></label>
            <label>About ₱<input inputmode="decimal" placeholder="17,500" bind:value={p.amountText} /></label>
          </div>
        </section>
      {/each}
      <button class="toggle press" class:on={hasIncentive} aria-pressed={hasIncentive} onclick={() => (hasIncentive = !hasIncentive)}>
        <span class="tick" aria-hidden="true">{hasIncentive ? '✓' : '+'}</span> I also get incentives (amount varies)
      </button>
      {#if hasIncentive}
        <section class="glass card">
          <div class="ct">Incentives</div>
          <div class="grid3">
            <label>Day from<input type="number" min="1" max="31" bind:value={inc.startDay} /></label>
            <label>to<input type="number" min="1" max="31" bind:value={inc.endDay} /></label>
            <label>Usually ₱<input inputmode="decimal" placeholder="3,000" bind:value={inc.amountText} /></label>
          </div>
        </section>
      {/if}
    {:else if step === 2}
      <h2>Where does your money sit?</h2>
      <p class="sub">Today's balances. Emergency and goal money is kept out of what's safe to spend.</p>
      {#each accounts as a, i (i)}
        <section class="glass card">
          <div class="row">
            <input class="name" aria-label="Account name" bind:value={a.name} />
            <button class="x press" aria-label="Remove {a.name}" onclick={() => { accounts = removeAt(accounts, i); if (payrollAccount === i) payrollAccount = 0; else if (payrollAccount > i) payrollAccount -= 1; }} disabled={accounts.length === 1}>✕</button>
          </div>
          <div class="chips" role="radiogroup" aria-label="Type">
            {#each KINDS as [k, l] (k)}<button role="radio" aria-checked={a.kind === k} class="chip press" class:sel={a.kind === k} onclick={() => (a.kind = k)}>{l}</button>{/each}
          </div>
          <div class="chips" role="radiogroup" aria-label="Used for">
            {#each PURPOSES as [k, l] (k)}<button role="radio" aria-checked={a.purpose === k} class="chip press" class:sel={a.purpose === k} onclick={() => (a.purpose = k)}>{l}</button>{/each}
          </div>
          <div class="grid2">
            <label>Balance ₱<input inputmode="decimal" placeholder="0" bind:value={a.balanceText} /></label>
            <label class="check"><input type="checkbox" bind:checked={a.insured} /> PDIC insured</label>
          </div>
          <button class="toggle small press" class:on={payrollAccount === i} aria-pressed={payrollAccount === i} onclick={() => (payrollAccount = i)}>
            <span class="tick" aria-hidden="true">{payrollAccount === i ? '✓' : ''}</span> Pay lands here
          </button>
        </section>
      {/each}
      <button class="add press" onclick={() => (accounts = [...accounts, { name: 'New account', kind: 'bank', balanceText: '', purpose: 'spending', insured: false }])}>+ Add an account</button>
      {#if emergencyInWallet}
        <p class="warn" role="status"><span aria-hidden="true">!</span> Keep the emergency fund in an insured bank deposit, not an e-wallet or cash.</p>
      {:else if !hasEmergency}
        <p class="hint">No emergency fund yet? That's fine: it becomes a goal later.</p>
      {/if}
    {:else if step === 3}
      <h2>Credit cards</h2>
      <p class="sub">The balance on your latest statement. Skip this if you have none.</p>
      {#each cards as k, i (i)}
        <section class="glass card">
          <div class="row">
            <input class="name" aria-label="Bank" placeholder="Bank (e.g. BPI)" bind:value={k.issuer} />
            <button class="x press" aria-label="Remove card" onclick={() => (cards = removeAt(cards, i))}>✕</button>
          </div>
          <div class="grid3">
            <label>Last digits<input inputmode="numeric" maxlength="4" bind:value={k.lastDigits} /></label>
            <label>Limit ₱<input inputmode="decimal" bind:value={k.limitText} /></label>
            <label>Statement ₱<input inputmode="decimal" placeholder="0" bind:value={k.balanceText} /></label>
            <label>Statement day<input type="number" min="1" max="31" bind:value={k.statementDay} /></label>
            <label>Due day<input type="number" min="1" max="31" bind:value={k.dueDay} /></label>
          </div>
        </section>
      {/each}
      <button class="add press" onclick={() => (cards = [...cards, { issuer: '', lastDigits: '', limitText: '', statementDay: 10, dueDay: 30, balanceText: '' }])}>+ Add a card</button>
    {:else if step === 4}
      <h2>Loans and PayLater</h2>
      <p class="sub">Salary loans, lending apps, gadget installments, SPayLater… Enter what's still running.</p>
      {#each loans as l, i (i)}
        <section class="glass card">
          <div class="row">
            <input class="name" aria-label="Lender" placeholder="From (e.g. Home Credit)" bind:value={l.lender} />
            <button class="x press" aria-label="Remove loan" onclick={() => (loans = removeAt(loans, i))}>✕</button>
          </div>
          <div class="chips" role="radiogroup" aria-label="Loan type">
            {#each LOAN_KINDS as [k, lab] (k)}<button role="radio" aria-checked={l.kind === k} class="chip press" class:sel={l.kind === k} onclick={() => (l.kind = k)}>{lab}</button>{/each}
          </div>
          <div class="grid3">
            <label>For<input placeholder="Laptop" bind:value={l.purpose} /></label>
            <label>Installment ₱<input inputmode="decimal" bind:value={l.installmentText} /></label>
            <label>Due day<input type="number" min="1" max="31" bind:value={l.dueDay} /></label>
            <label>Payments total<input type="number" min="1" bind:value={l.term} /></label>
            <label>Still to pay<input type="number" min="1" bind:value={l.left} /></label>
            <label class="check"><input type="checkbox" checked={l.frequency === 'semi_monthly'} onchange={(e) => (l.frequency = e.currentTarget.checked ? 'semi_monthly' : 'monthly')} /> Every cutoff</label>
          </div>
        </section>
      {/each}
      <button class="add press" onclick={() => (loans = [...loans, newLoan()])}>+ Add a loan</button>
    {:else if step === 5}
      <h2>Your motorcycle</h2>
      <div class="seg three" role="radiogroup" aria-label="Motorcycle">
        {#each [['none', 'No motorcycle'], ['paid', 'Paid off'], ['installment', 'On installment']] as [k, lab] (k)}
          <button role="radio" aria-checked={moto === k} class="press" class:sel={moto === k} onclick={() => (moto = k as typeof moto)}>{lab}</button>
        {/each}
      </div>
      {#if moto === 'installment'}
        <section class="glass card">
          <div class="grid3">
            <label>From<input placeholder="Motortrade" bind:value={motoLoan.lender} /></label>
            <label>Monthly ₱<input inputmode="decimal" bind:value={motoLoan.installmentText} /></label>
            <label>Due day<input type="number" min="1" max="31" bind:value={motoLoan.dueDay} /></label>
            <label>Payments total<input type="number" min="1" bind:value={motoLoan.term} /></label>
            <label>Still to pay<input type="number" min="1" bind:value={motoLoan.left} /></label>
          </div>
        </section>
      {/if}
      <h2 class="mt">Monthly essentials</h2>
      <p class="sub">A rough figure for rent, bills, food and fuel. The first 30 days measure the real one.</p>
      <section class="glass card">
        <label>About ₱ a month<input inputmode="decimal" placeholder="15,000" bind:value={essentialsText} /></label>
      </section>
    {:else}
      <div class="hero">
        <div class="coach-orb orb-big" aria-hidden="true"></div>
        <h1>Ready</h1>
        <p class="sub">Next: log every day for 30 days. That's Level 0: the app learns your real split and pace, then sets your budget.</p>
        <ul class="what">
          <li>{twoPayrolls ? 'Two payrolls' : 'One payroll'}{hasIncentive ? ' + incentives' : ''}</li>
          <li>{accounts.length} account{accounts.length === 1 ? '' : 's'}, {cards.length} card{cards.length === 1 ? '' : 's'}</li>
          <li>{loans.length + (moto === 'installment' ? 1 : 0)} loan{loans.length + (moto === 'installment' ? 1 : 0) === 1 ? '' : 's'}</li>
        </ul>
        <p class="hint">You can change all of this later in Settings.</p>
      </div>
    {/if}
    </div>
    {/key}

    {#if error}<p class="err" role="alert">{error}</p>{/if}

    <div class="foot">
      {#if step === 0}
        <button class="press cta" onclick={next}>Start</button>
        {#if debug}<button class="press link" onclick={demo}>Load sample data (debug build)</button>{/if}
      {:else if step < STEPS.length - 1}
        <button class="press cta" onclick={next}>{(step === 3 && cards.length === 0) || (step === 4 && loans.length === 0) ? 'None, continue' : 'Continue'}</button>
      {:else}
        <button class="press cta" disabled={saving} onclick={finish}>{saving ? 'Saving…' : 'Save and start'}</button>
      {/if}
    </div>
  </div>
</div>

<style>
  .mark { width: 96px; height: 96px; }
  .restore { align-self: center; height: 44px; padding: 0 18px; border: 0; border-radius: 999px; background: rgba(255,255,255,.08); color: var(--ink); font: inherit; font-weight: 700; font-size: 13.5px; cursor: pointer; }
  .wrap { position: absolute; inset: 0; z-index: 40; background: var(--bg); overflow: hidden; }
  .page { position: absolute; inset: 0; display: flex; flex-direction: column; padding: calc(var(--sat) + 12px) calc(var(--sar) + var(--gut)) calc(var(--sab) + 14px) calc(var(--sal) + var(--gut)); }
  .head { display: flex; align-items: center; justify-content: space-between; margin-bottom: 8px; }
  .round { width: 40px; height: 40px; border-radius: 50%; border: 0; display: grid; place-items: center; cursor: pointer; }
  .dots { display: flex; gap: 6px; }
  .d { width: 18px; height: 5px; border-radius: 999px; background: rgba(255,255,255,.14); transition: background-color .4s ease; }
  .d.on { background: var(--ink); }
  .body { flex: 1; overflow-y: auto; scrollbar-width: none; display: flex; flex-direction: column; gap: 10px; padding-bottom: 12px; }
  .body::-webkit-scrollbar { display: none; }
  .enter { animation: in .45s var(--e-emph) backwards; }
  @keyframes in { from { opacity: 0; transform: translateX(24px); } }
  .hero { margin: auto 0; display: flex; flex-direction: column; gap: 12px; }
  /* The scroll area would clip the glow at its left edge. */
  .orb-big { margin-left: 18px; width: 64px; height: 64px; border-radius: 50%; }
  h1 { margin: 0; font-size: 30px; line-height: 1.1; font-weight: 800; letter-spacing: -.03em; }
  h2 { margin: 4px 0 0; font-size: 22px; font-weight: 800; letter-spacing: -.02em; }
  h2.mt { margin-top: 14px; }
  .sub { margin: 0; font-size: 13px; line-height: 1.45; color: var(--ink-2); }
  .what { margin: 4px 0 0; padding-left: 18px; font-size: 13.5px; line-height: 1.9; color: rgba(244,244,246,.85); }
  .hint { margin: 0; font-size: 12.5px; color: var(--ink-2); }
  .card { border-radius: 20px; padding: 12px; display: flex; flex-direction: column; gap: 9px; }
  .ct { font-size: 13px; font-weight: 800; }
  .row { display: flex; gap: 8px; align-items: center; }
  .grid2 { display: grid; grid-template-columns: 1fr 1fr; gap: 8px; align-items: end; }
  .grid3 { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 8px; align-items: end; }
  label { display: flex; flex-direction: column; gap: 4px; font-size: 11px; font-weight: 700; color: var(--ink-2); }
  label.check { flex-direction: row; align-items: center; gap: 6px; height: 40px; }
  input { height: 40px; border: 0; border-radius: 12px; padding: 0 10px; background: rgba(255,255,255,.07); color: var(--ink); font: inherit; font-size: 14px; font-weight: 700; min-width: 0; }
  input[type='checkbox'] { width: 18px; height: 18px; accent-color: var(--ok); }
  input:focus-visible { outline: 2px solid var(--set); }
  .name { flex: 1; font-size: 15px; font-weight: 800; }
  .x { width: 32px; height: 32px; border: 0; border-radius: 50%; background: rgba(255,255,255,.07); color: var(--ink-2); cursor: pointer; }
  .x:disabled { opacity: .3; }
  .chips { display: flex; gap: 6px; flex-wrap: wrap; }
  .chip { height: 30px; padding: 0 10px; border: 0; border-radius: 999px; font-size: 12px; font-weight: 700; cursor: pointer; background: rgba(255,255,255,.07); color: var(--ink); }
  .chip.sel { background: var(--ink); color: #101014; }
  .seg { display: grid; grid-template-columns: 1fr 1fr; gap: 6px; padding: 4px; border-radius: 16px; background: rgba(255,255,255,.06); }
  .seg.three { grid-template-columns: repeat(3, 1fr); }
  .seg button { height: 38px; border: 0; border-radius: 12px; background: none; color: var(--ink-2); font: inherit; font-size: 12.5px; font-weight: 800; cursor: pointer; }
  .seg button.sel { background: var(--ink); color: #101014; }
  .toggle { align-self: flex-start; display: flex; align-items: center; gap: 8px; height: 36px; padding: 0 12px 0 8px; border: 0; border-radius: 999px; background: rgba(255,255,255,.07); color: var(--ink); font: inherit; font-size: 12.5px; font-weight: 700; cursor: pointer; }
  .toggle.small { height: 30px; font-size: 12px; }
  .toggle.on { background: rgba(52,211,153,.16); color: var(--ok); }
  .tick { width: 20px; height: 20px; border-radius: 50%; display: grid; place-items: center; background: rgba(255,255,255,.1); font-size: 11px; }
  .add { height: 44px; border: 1.5px dashed rgba(255,255,255,.18); border-radius: 16px; background: none; color: var(--ink); font: inherit; font-size: 13px; font-weight: 800; cursor: pointer; }
  .warn { margin: 0; display: flex; gap: 8px; align-items: flex-start; font-size: 12.5px; line-height: 1.4; color: var(--watch); }
  .warn span { flex-shrink: 0; width: 18px; height: 18px; border-radius: 50%; display: grid; place-items: center; background: var(--watch); color: var(--watch-ink); font-weight: 900; font-size: 12px; }
  .err { margin: 0 0 8px; font-size: 12.5px; color: var(--over); }
  .foot { display: flex; flex-direction: column; gap: 8px; }
  .cta { height: 52px; border: 0; border-radius: 18px; background: var(--action); color: #fff; font: inherit; font-size: 15px; font-weight: 800; box-shadow: 0 10px 24px rgba(255,106,43,.45); cursor: pointer; }
  .cta:disabled { opacity: .5; }
  .link { height: 36px; border: 0; background: none; color: var(--ink-2); font: inherit; font-size: 12.5px; font-weight: 700; cursor: pointer; }
  @media (prefers-reduced-motion: reduce) { .enter { animation: none; } }
</style>

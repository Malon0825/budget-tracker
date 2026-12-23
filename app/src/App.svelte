<script lang="ts">
  // App shell: background, scrims and dock are fixed anchors; only the page changes (PLAN §6B.2).
  import { listen } from '@tauri-apps/api/event';
  import CelebrationCard from './lib/components/Celebration.svelte';
  import Dock from './lib/components/Dock.svelte';
  import Home from './lib/screens/Home.svelte';
  import Insights from './lib/screens/Insights.svelte';
  import Loans from './lib/screens/Loans.svelte';
  import Assistant from './lib/screens/Assistant.svelte';
  import Reports from './lib/screens/Reports.svelte';
  import Files from './lib/screens/Files.svelte';
  import Live from './lib/screens/Live.svelte';
  import Lock from './lib/components/Lock.svelte';
  import QuickAdd from './lib/screens/QuickAdd.svelte';
  import Today from './lib/screens/Today.svelte';
  import Transactions from './lib/screens/Transactions.svelte';
  import Onboarding from './lib/screens/Onboarding.svelte';
  import Settings from './lib/screens/Settings.svelte';
  import Diagnostics from './lib/screens/Diagnostics.svelte';
  import Goals from './lib/screens/Goals.svelte';
  import Inbox from './lib/screens/Inbox.svelte';
  import Receipt from './lib/screens/Receipt.svelte';
  import type { Tab } from './lib/nav';
  import { fadeThrough, containerOpen, containerClose, pauseWhenHidden, predictiveBack, setBackEnabled, watchPages } from './lib/motion';
  import { inTauri, openDb, needsOnboarding, syncReminders, drainCaptures, takeOpen, nextCelebration, celebrationSeen, type Celebration } from './lib/ipc';

  let tab: Tab = $state('home');
  // Locked until the user unlocks (biometric or device PIN). Browser dev runs skip the lock.
  let locked = $state(inTauri);
  let hiddenAt = 0;
  const RELOCK_AFTER_MS = 60_000;

  // Screens mount once the encrypted database is open (it opens while the lock is up).
  let ready = $state(!inTauri);
  let dbError = $state('');
  // Browser dev runs (no Tauri) can preview onboarding with ?onboarding.
  let setupStep = $state(0);
  let onboarding = $state(!inTauri && new URLSearchParams(location.search).has('onboarding'));

  // Idle loops (liquid, glow) pause while the app is in the background (§6B.4).
  $effect(() => pauseWhenHidden());


  $effect(() => {
    if (!inTauri) return;
    openDb()
      .then(() => needsOnboarding())
      .then((n) => {
        onboarding = n;
        ready = true;
        sync();
        drain(true);
      })
      .catch((e) => (dbError = String(e)));
    const onVis = () => {
      // Back in front: pick up payments captured meanwhile (and shared texts).
      if (document.visibilityState === 'visible' && ready) drain();
      if (document.visibilityState === 'hidden') hiddenAt = Date.now();
      else if (hiddenAt && Date.now() - hiddenAt > RELOCK_AFTER_MS) locked = true;
    };
    document.addEventListener('visibilitychange', onVis);
    const onShared = () => { if (ready) drain(); };
    const onOpen = () => (asked += 1);
    window.addEventListener('shared', onShared);
    window.addEventListener('openrequest', onOpen);
    // A payment message in new wording was read in the background.
    const un = listen('captures', () => (reload += 1));
    return () => {
      document.removeEventListener('visibilitychange', onVis);
      window.removeEventListener('shared', onShared);
      window.removeEventListener('openrequest', onOpen);
      un.then((f) => f());
    };
  });

  // Reminders, the widget's status and finished months; then anything worth celebrating.
  function sync() {
    syncReminders().catch(() => {}).then(() => nextCelebration()).then((c) => (party = c ?? null)).catch(() => {});
  }

  /** Payments captured while the app was away, and texts or screenshots shared to it. */
  function drain(always = false) {
    drainCaptures()
      .then(([a, p, nothing]) => {
        if (always || a + p > 0) reload += 1;
        if (nothing > 0) say("No payment found in what you shared.");
      })
      .catch(() => {});
  }

  let party = $state<Celebration | null>(null);
  let note = $state('');
  function say(t: string) {
    note = t;
    setTimeout(() => (note = ''), 4000);
  }

  // The tile, the widget or a notification asked for a screen: open it once unlocked.
  let asked = $state(0);
  $effect(() => {
    void asked;
    if (!inTauri || !ready || locked || onboarding) return;
    takeOpen()
      .then((t) => {
        if (t === 'talk') { adding = false; live = true; }
        else if (t === 'add') { live = false; adding = true; }
      })
      .catch(() => {});
  });

  // The dock answers the tap at once; the page follows when its data is in (§6B.2).
  let docked: Tab = $state('home');

  function closePages() {
    showToday = false;
    showTx = false;
    showSettings = false;
    showDiag = false;
    showGoals = false;
    showInbox = false;
    showReceipt = false;
    showReports = false;
    showFiles = false;
  }

  function select(next: Tab) {
    docked = next;
    if (next === tab) containerClose(closePages);
    else fadeThrough(next, () => { closePages(); tab = next; });
  }

  let adding = $state(false);
  // A spend typed in the assistant chat, opened in Quick add to check and save.
  let addPhrase = $state<string | null>(null);
  let addCategory = $state<number | null>(null);
  let addMove = $state<{ to: number; amountText: string } | null>(null);
  let showToday = $state(false);
  let showTx = $state(false);
  let showSettings = $state(false);
  let showDiag = $state(false);
  let showGoals = $state(false);
  let showInbox = $state(false);
  let showReceipt = $state(false);
  let live = $state(false);
  let showReports = $state(false);
  let showFiles = $state(false);
  let reload = $state(0);

  /** Quick add grows out of whatever opened it: the + button, a tile, a chat draft. */
  const add = () => containerOpen('quickadd', () => (adding = true));
  function added() {
    adding = false;
    addPhrase = null;
    addCategory = null;
    addMove = null;
  }

  // Reminders follow the data (dues, pay events); resync after changes.
  $effect(() => {
    if (reload > 0 && inTauri) sync();
  });

  // A side income logged in Quick add: Home opens its plan (§5.4 windfalls).
  let planEvent = $state<number | null>(null);

  let ticked = $state(false);
  function saved(ev?: number) {
    added();
    ticked = true;
    setTimeout(() => (ticked = false), 1100);
    if (ev) planEvent = ev;
    reload += 1;
    if (tab !== 'home') select('home');
  }

  // Android back closes the top layer first, then returns to Home, then leaves the app.
  const canGoBack = $derived(!locked && (!onboarding || showFiles || setupStep > 0) && (!!party || showFiles || showReports || adding || live || showReceipt || showTx || showToday || showInbox || showGoals || showSettings || showDiag || setupStep > 0 || tab !== 'home'));
  $effect(() => setBackEnabled(canGoBack));
  function closeParty() {
    if (party) celebrationSeen(party.key).then(() => nextCelebration()).then((c) => (party = c ?? null)).catch(() => {});
    party = null;
  }
  function goBack() {
    if (party && !live) closeParty();
    else if (adding) added();
    else if (live) live = false;
    else if (showFiles) showFiles = false;
    else if (onboarding) setupStep = Math.max(0, setupStep - 1);
    else if (showReports) showReports = false;
    else if (showReceipt) showReceipt = false;
    else if (showTx) showTx = false;
    else if (showToday) showToday = false;
    else if (showInbox) showInbox = false;
    else if (showGoals) showGoals = false;
    else if (showDiag) showDiag = false;
    else if (showSettings) showSettings = false;
    else if (tab !== 'home') select('home');
  }
  $effect(() => predictiveBack(() => !party || live, goBack));

  let shell = $state<HTMLElement>();
  $effect(() => (shell ? watchPages(shell) : undefined));
</script>

<div class="app" bind:this={shell}>
  <div aria-hidden="true" class="glow glow-a glow-soft drift"></div>
  <div aria-hidden="true" class="glow glow-b glow-soft"></div>

  {#if dbError}
    <p class="db-error" role="alert">The database couldn't be opened: {dbError}</p>
  {:else if ready}
  {#key tab}
    {#if tab === 'home'}
      <Home {reload} onopentoday={() => containerOpen('today', () => (showToday = true))} onsettings={() => containerOpen('settings', () => (showSettings = true))} ongoals={() => containerOpen('goals', () => (showGoals = true))} oninbox={() => containerOpen('inbox', () => (showInbox = true))} {planEvent} onplanshown={() => (planEvent = null)} />
    {:else if tab === 'insights'}
      <Insights onreports={() => containerOpen('reports', () => (showReports = true))} />
    {:else if tab === 'loans'}
      <Loans />
    {:else}
      <Assistant onlog={(p) => { addPhrase = p; add(); }} onchanged={() => (reload += 1)} onlive={() => containerOpen('none', () => (live = true))} />
    {/if}
  {/key}
  {/if}

  <div class="topfade" aria-hidden="true"></div>
  <div class="botfade" aria-hidden="true"></div>
  <Dock current={docked} onselect={select} onadd={add} {ticked} />
  {#if showToday && ready}
      <Today {reload} onback={() => containerClose(() => (showToday = false))} onadd={(c) => { addCategory = c ?? null; add(); }} onall={() => containerOpen('transactions', () => (showTx = true))} />
  {/if}
  {#if showTx && ready}
    <Transactions onback={() => containerClose(() => (showTx = false))} onchanged={() => (reload += 1)} />
  {/if}
  {#if showInbox && ready}
    <Inbox onback={() => containerClose(() => (showInbox = false))} onchanged={() => (reload += 1)} />
  {/if}
  {#if showGoals && ready}
    <Goals {reload} ontransfer={(to, amountText) => { addMove = { to, amountText }; add(); }} onback={() => containerClose(() => (showGoals = false))} onchanged={() => (reload += 1)} />
  {/if}
  {#if showSettings && ready}
    <Settings onback={() => containerClose(() => (showSettings = false))} onchanged={() => (reload += 1)} ondiagnostics={() => containerOpen('diagnostics', () => (showDiag = true))} onfiles={() => containerOpen('files', () => (showFiles = true))} />
  {/if}
  {#if showDiag && ready}
    <Diagnostics onback={() => containerClose(() => (showDiag = false))} />
  {/if}
  {#if onboarding && ready}
    <Onboarding bind:step={setupStep} ondone={() => { onboarding = false; setupStep = 0; reload += 1; }} onrestore={() => containerOpen('files', () => (showFiles = true))} />
  {/if}
  {#if party && !locked && !onboarding && !live}<CelebrationCard c={party} onclose={closeParty} />{/if}
  {#if note}<p class="note" role="status">{note}</p>{/if}
  {#if showReports && ready}
    <Reports onback={() => containerClose(() => (showReports = false))} />
  {/if}
  {#if showFiles && ready}
    <Files restoreOnly={onboarding} onback={() => containerClose(() => (showFiles = false))} onchanged={() => (reload += 1)} />
  {/if}
  {#if showReceipt && ready}
    <Receipt onback={() => containerClose(() => (showReceipt = false))} onsaved={() => containerClose(() => { showReceipt = false; ticked = true; setTimeout(() => (ticked = false), 1100); reload += 1; })} />
  {/if}
  {#if live && ready && !locked}
    <Live
      onchat={() => containerClose(() => (live = false))}
      onsettings={() => containerOpen('settings', () => { live = false; showSettings = true; })}
      onedit={(p) => containerOpen('quickadd', () => { live = false; addPhrase = p; adding = true; })}
      onchanged={() => (reload += 1)}
    />
  {/if}
  {#if adding}
    <QuickAdd initialPhrase={addPhrase} initialCategory={addCategory} initialTransfer={addMove} onreceipt={() => { adding = false; showReceipt = true; }} onclose={() => containerClose(added)} onsaved={(ev) => containerClose(() => saved(ev))} />
  {/if}
  {#if locked}
    <Lock onunlocked={() => (locked = false)} />
  {/if}
</div>

<style>
  .app {
    position: fixed;
    inset: 0 0 var(--kbh, 0px);
    overflow: hidden;
    overflow: clip; /* never scrolled by a focused field */
    background: var(--bg);
    color: var(--ink);
    font-family: var(--font);
  }
  .glow { position: absolute; pointer-events: none; }
  .glow-a { width: 340px; height: 340px; left: -120px; top: 90px; --g: var(--learn); opacity: 0.26; }
  .glow-b { width: 300px; height: 300px; right: -140px; top: 430px; --g: #6d4cff; opacity: 0.24; }
.db-error { position: absolute; top: 40%; left: 24px; right: 24px; text-align: center; color: var(--ink-2); }
  /* the top scrim covers the status-bar inset plus a soft fade (§6C) */
  :global(.app .topfade) { height: calc(var(--sat) + 56px); }
  .note { position: absolute; left: 24px; right: 24px; bottom: calc(var(--sab) + 104px); z-index: 50; margin: 0; padding: 12px 16px; border-radius: 16px; text-align: center; font-size: 13.5px; font-weight: 700; background: #23232B; color: var(--ink); }
</style>

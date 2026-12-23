<script lang="ts">
  // Assistant (design/Assistant.dc.html). Questions go rules → data tool → reply; with the
  // on-device model loaded it words the reply, and each sentence arrives (number-checked) as
  // it is written. Without it, the reply is Rust's own sentence. Live opens the same conversation by
  // voice (Live.svelte).
  import { onMount, tick } from 'svelte';
  import { listen } from '@tauri-apps/api/event';
  import Screen from '../components/Screen.svelte';
  import { ask, inTauri } from '../ipc';
  import { chat, said, replied, logTapped } from '../chat.svelte';
  import { reducedMotion } from '../motion';
  import Draft from '../components/Draft.svelte';

  interface Props {
    /** Open Quick add with a typed spend to check and save. */
    onlog?: (phrase: string) => void;
    /** Data changed (spends logged from the chat). */
    onchanged?: () => void;
    onlive?: () => void;
  }
  let { onlog, onchanged, onlive }: Props = $props();

  let q = $state('');
  let busy = $state(false);
  const SUGGEST = ['How much did I spend today?', 'Can I still spend tonight?', 'This month vs last month', 'When am I debt-free?'];

  // The newest message stays in view, right above the question box.
  let log = $state<HTMLElement>();
  async function toEnd(smooth = true) {
    await tick();
    const s = log?.closest('.scroll');
    s?.scrollTo({ top: s.scrollHeight, behavior: smooth && !reducedMotion() ? 'smooth' : 'auto' });
  }

  // Sentences streamed for the reply being written.
  let streaming = $state<string[]>([]);
  onMount(() => {
    if (chat.msgs.length) toEnd(false);
    if (!inTauri) return;
    const un = listen<string>('assistant-sentence', (e) => {
      if (busy) { streaming = [...streaming, e.payload]; toEnd(); }
    });
    return () => { un.then((f) => f()); };
  });

  async function send(text: string) {
    const t = text.trim();
    if (!t || busy) return;
    said(t);
    q = '';
    busy = true;
    streaming = [];
    toEnd();
    try {
      const r = await ask(t);
      replied(r);
      if (r.logged) onchanged?.();
    } catch (e) {
      chat.msgs.push({ from: 'coach', text: `Couldn't answer that: ${String(e)}` });
    }
    streaming = [];
    busy = false;
    toEnd();
  }
</script>

<Screen label="Assistant">
  <header class="head">
    <h1>Assistant</h1>
    <div class="glass seg" role="tablist" aria-label="Mode">
      <button role="tab" aria-selected="true" class="on">Chat</button>
      <button role="tab" aria-selected="false" onclick={onlive}>Live</button>
    </div>
  </header>
  {#if chat.msgs.length === 0}
    <section class="orbwrap" aria-hidden="true">
      <div class="coach-orb big"></div>
    </section>
    <p class="hint">Ask about your money. Answers come straight from your data on this phone.</p>
  {/if}
  <div class="log" aria-live="polite" bind:this={log}>
    {#each chat.msgs as m, i (i)}
      <div class="msg {m.from}">{#if m.from === 'coach'}<span class="dot" aria-hidden="true"></span>{/if}<span>{m.text}</span></div>
      {#if m.items && m.items.length}
        <div class="glass draft">
          <Draft msg={m} onlog={async () => { if (await logTapped(m)) onchanged?.(); }} onedit={onlog && (() => m.draft && onlog?.(m.draft))} />
        </div>
      {/if}
    {/each}
    {#if busy}
      <div class="msg coach" class:thinking={streaming.length === 0}><span class="dot" aria-hidden="true"></span><span>{streaming.length ? streaming.join(' ') : '…'}</span></div>
    {/if}
  </div>
  <div class="composer" class:chatting={chat.msgs.length > 0}>
  <div class="chips">
    {#each SUGGEST as s (s)}<button class="press chip" onclick={() => send(s)}>{s}</button>{/each}
  </div>
  <form class="askrow" onsubmit={(e) => { e.preventDefault(); send(q); }}>
    <input aria-label="Ask" placeholder="Magkano nagastos ko this week?" bind:value={q} />
    <button class="press go" type="submit" disabled={busy || !q.trim()} aria-label="Send">↑</button>
  </form>
  </div>
</Screen>

<style>
  .head { display: flex; align-items: center; justify-content: space-between; }
  h1 { margin: 0; font-size: 28px; font-weight: 800; letter-spacing: -0.035em; }
  .seg { border-radius: 999px; padding: 4px; display: flex; gap: 4px; }
  .seg button { height: 36px; padding: 0 16px; border: 0; border-radius: 999px; background: transparent; color: rgba(244,244,246,.72); font: inherit; font-weight: 700; font-size: 13px; }
  .seg button.on { background: rgba(139,123,255,.22); color: #D6CEFF; }
  .orbwrap { display: grid; place-items: center; padding: 30px 0 6px; }
  .big { width: 120px; height: 120px; border-radius: 50%; }
  .hint { margin: 0; text-align: center; font-size: 14px; line-height: 1.5; color: var(--ink-2); padding: 0 12px; }
  .log { display: flex; flex-direction: column; gap: 8px; }
  .msg { max-width: 86%; padding: 10px 12px; border-radius: 16px; font-size: 14px; line-height: 1.45; display: flex; gap: 8px; align-items: flex-start; }
  .msg.me { align-self: flex-end; background: rgba(255,255,255,.1); }
  .msg.coach { align-self: flex-start; background: rgba(139,123,255,.12); box-shadow: inset 0 0 0 1px rgba(139,123,255,.22); }
  .thinking .dot { animation: think 1s var(--e-emph) infinite alternate; }
  @keyframes think { from { transform: scale(.8); opacity: .6; } to { transform: scale(1.1); opacity: 1; } }
  @media (prefers-reduced-motion: reduce) { .thinking .dot { animation: none; } }
  .draft { align-self: flex-start; margin-left: 22px; min-width: 62%; border-radius: 16px; padding: 2px 12px 12px; }
  .dot { width: 14px; height: 14px; border-radius: 50%; flex: none; margin-top: 3px; background: conic-gradient(#8B7BFF, #C9BFFF, #6D4CFF, #8B7BFF); }
  .composer { position: sticky; bottom: calc(max(16px, var(--sab) + 8px) + 98px - var(--sab) - 130px); margin-top: auto; z-index: 5; display: flex; flex-direction: column; gap: 10px; }
  :global(html.kb) .composer { bottom: 0; }
  .chips { display: flex; gap: 6px; flex-wrap: wrap; }
  /* Once talking, the suggestions shrink to one row that slides. */
  .chatting .chips { flex-wrap: nowrap; overflow-x: auto; scrollbar-width: none; margin: 0 calc(var(--gut) * -1); padding: 0 var(--gut); }
  .chatting .chip { flex: none; background: #1D1D24; }
  .chip { height: 34px; padding: 0 11px; border: 0; border-radius: 999px; background: rgba(255,255,255,.07); color: var(--ink); font: inherit; font-size: 12px; font-weight: 700; cursor: pointer; }
  /* Short screens and the open keyboard: one row of suggestions, a smaller orb. */
  @media (max-height: 660px) {
    .orbwrap { padding: 6px 0 0; }
    .big { width: 72px; height: 72px; }
    .chips { flex-wrap: nowrap; overflow-x: auto; scrollbar-width: none; margin: 0 calc(var(--gut) * -1); padding: 0 var(--gut); }
    .chip { flex: none; background: #1D1D24; }
  }
  @media (max-height: 480px) { .orbwrap { display: none; } }
  .askrow { display: flex; gap: 8px; }
  .askrow input { flex: 1; height: 46px; border: 0; border-radius: 16px; padding: 0 14px; background: #1D1D24; box-shadow: inset 0 1px 0 rgba(255,255,255,.14), 0 8px 24px rgba(0,0,0,.45); color: var(--ink); font: inherit; font-size: 14px; min-width: 0; }
  .go { width: 46px; height: 46px; border: 0; border-radius: 50%; background: var(--action); color: #fff; font-size: 18px; font-weight: 800; cursor: pointer; }
  .go:disabled { opacity: .5; }
</style>

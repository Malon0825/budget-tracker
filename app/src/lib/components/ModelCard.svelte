<script lang="ts">
  // On-device model (PLAN §9A.2): download on first use, resumable; everything works without
  // it (rules and templates). Sizes and progress come from Rust.
  import { onMount } from 'svelte';
  import { listen } from '@tauri-apps/api/event';
  import { modelsView, downloadModel, pauseDownload, removeModel, useModel, type ModelsView, type ModelProgress } from '../ipc';
  import { haptic } from '../haptics';

  let v = $state<ModelsView | null>(null);
  let error = $state('');
  let armed = $state<string | null>(null);

  function load() {
    modelsView().then((x) => (v = x)).catch((e) => (error = String(e)));
  }

  async function run(f: () => Promise<void>) {
    error = '';
    try { await f(); } catch (e) { error = String(e); haptic('error'); }
    load();
  }

  onMount(() => {
    load();
    const un = [
      listen<ModelProgress>('model-progress', (e) => {
        const p = e.payload;
        if (p.message) error = p.message;
        if (v && p.status === 'downloading') {
          v.rows = v.rows.map((r) => (r.key === p.key ? { ...r, status: 'downloading', progressBp: p.progressBp } : r));
        } else {
          load();
        }
      }),
      listen<string>('model-loaded', () => load()),
    ];
    return () => un.forEach((u) => u.then((f) => f()));
  });
</script>

<h2 class="lbl">On-device assistant</h2>
<section class="glass card">
  <div class="muted s">Without a model, the coach and assistant use built-in sentences. With one, they talk more naturally; every number is still checked against your data.</div>
  {#if v}
    {#each v.rows as m (m.key)}
      <div class="row">
        <div class="grow">
          <div class="name">{m.name}{#if m.active}<span class="tag">in use</span>{:else if m.role === 'vision'}<span class="tag">receipts</span>{/if}</div>
          <div class="muted s">{m.sizeText}{#if m.status === 'downloading'} · downloading {Math.floor(m.progressBp / 100)}%{:else if m.status === 'paused'} · paused at {Math.floor(m.progressBp / 100)}%{:else if m.status === 'failed'} · failed{/if}</div>
          {#if m.status === 'downloading' || m.status === 'paused'}
            <div class="bar" aria-hidden="true"><i style="transform: scaleX({m.progressBp / 10000})"></i></div>
          {/if}
        </div>
        {#if m.status === 'downloading'}
          <button class="press chip" onclick={() => run(pauseDownload)}>Pause</button>
        {:else if m.status === 'ready'}
          {#if !m.active && m.role === 'text'}<button class="press chip" onclick={() => run(() => useModel(m.key))}>Use</button>{/if}
          {#if armed === m.key}
            <button class="press chip danger" onclick={() => { armed = null; run(async () => { await removeModel(m.key); haptic('remove'); }); }}>Delete file</button>
          {:else}
            <button class="press chip" onclick={() => { armed = m.key; haptic('arm'); }}>Remove</button>
          {/if}
        {:else}
          <button class="press chip cta" onclick={() => run(() => downloadModel(m.key))}>{m.status === 'paused' ? 'Resume' : 'Download'}</button>
        {/if}
      </div>
    {/each}
    <div class="muted s">{v.note}</div>
  {/if}
  {#if error}<div class="err s" role="alert">{error}</div>{/if}
</section>

<style>
  h2 { margin: 10px 4px 0; color: var(--ink-2); }
  .card { border-radius: 18px; padding: 12px; display: flex; flex-direction: column; gap: 9px; }
  .muted { color: var(--ink-3); }
  .row { display: flex; align-items: center; gap: 10px; padding: 10px 0; border-top: 1px solid rgba(255,255,255,.06); }
  .grow { flex: 1; min-width: 0; }
  .name { font-weight: 700; font-size: 14px; }
  .s { font-size: 11.5px; }
  .tag { margin-left: 8px; font-size: 11px; font-weight: 700; color: var(--coach-soft); }
  .bar { height: 6px; border-radius: 99px; background: rgba(255,255,255,.08); margin-top: 6px; overflow: hidden; }
  .bar i { display: block; height: 100%; background: var(--coach); transform-origin: left; transition: transform .3s; }
  .chip { flex: none; min-height: 38px; padding: 0 14px; border-radius: 999px; font-weight: 700; font-size: 12.5px; background: rgba(255,255,255,.08); color: inherit; border: 0; }
  .chip.cta { background: var(--action); color: #1a0d05; }
  .chip.danger { background: rgba(255,92,92,.18); color: #FF5C5C; }
  .err { color: #FF5C5C; margin-top: 8px; }
</style>

<script lang="ts">
  import { api, type AppConfig, type LiveSnapshot } from '../api/veil';
  import MonitorList from '../components/MonitorList.svelte';
  import SectionHeader from '../components/SectionHeader.svelte';
  import Toggle from '../components/Toggle.svelte';

  interface Props {
    config: AppConfig;
    snapshot: LiveSnapshot | null;
    onchange: (cfg: AppConfig) => void;
    onreset: () => void;
  }
  let { config, snapshot, onchange, onreset }: Props = $props();

  let protectedMonitors = $derived(
    (snapshot?.monitors ?? []).filter((m) => m.protected && m.connected)
  );
  let hasConnectedMonitors = $derived(
    (snapshot?.monitors ?? []).some((m) => m.connected)
  );

  function toggleProtect(id: string, protect: boolean) {
    const next = structuredClone($state.snapshot(config));
    const set = new Set(next.monitors.protected_ids);
    if (protect) set.add(id);
    else set.delete(id);
    next.monitors.protected_ids = Array.from(set);
    onchange(next);
  }

  function removeDisconnected(id: string) {
    const next = structuredClone($state.snapshot(config));
    next.monitors.protected_ids = next.monitors.protected_ids.filter((x) => x !== id);
    delete next.monitors.known_names[id];
    onchange(next);
  }

  const contextLabels: Record<string, string> = {
    comp_game: 'Competitive Game',
    normal_game: 'Normal Game',
    movie_playing: 'Video Playing',
    movie_paused: 'Video Paused',
    desktop: 'Desktop',
  };

  function phaseBadge(phase: string, dimPct: number) {
    switch (phase) {
      case 'pre_dim':
        return { text: `Pre-Dim ${dimPct}%`, cls: 'bg-amber-500/20 text-amber-300' };
      case 'dimmed':
        return { text: `Dimmed ${dimPct}%`, cls: 'bg-[#14B8A6]/20 text-[#2DD4BF]' };
      case 'manual_dim':
        return { text: `Manual Dim ${dimPct}%`, cls: 'bg-[#14B8A6]/20 text-[#2DD4BF]' };
      case 'manual_blackout':
        return { text: 'Blackout', cls: 'bg-red-500/20 text-red-300' };
      default:
        return { text: 'Active', cls: 'bg-emerald-500/20 text-emerald-300' };
    }
  }
</script>

<div class="space-y-4">
  <SectionHeader
    title="Monitors & Status"
    subtitle="Select which physical displays to protect. Every OLED Veil feature automatically scopes to your Protected Monitors.<br />Idle timers are tracked individually to each monitor."
    {onreset}
  />

  <div class="rounded-xl border border-white/7 bg-[#151820] p-4">
    <div class="mb-3 flex flex-wrap items-center justify-between gap-2">
      <h2 class="text-sm font-medium text-zinc-200">Displays</h2>
      <div class="flex items-center gap-3">
        <span class="text-xs text-zinc-500">
          {config.monitors.protected_ids.length} protected
        </span>
        <button
          type="button"
          disabled={!hasConnectedMonitors}
          onclick={() => api.identifyMonitors()}
          class="rounded-lg border border-white/10 bg-white/5 px-3 py-1.5 text-xs font-medium text-zinc-200 transition hover:bg-white/10 disabled:cursor-not-allowed disabled:opacity-40"
        >
          Identify Displays
        </button>
      </div>
    </div>
    <MonitorList
      monitors={snapshot?.monitors ?? []}
      ontoggle={toggleProtect}
      onremoveDisconnected={removeDisconnected}
    />
  </div>

  <!-- Quick Controls Bar -->
  <div class="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-white/7 bg-[#151820] p-4">
    <div class="flex items-center gap-3">
      <Toggle
        checked={snapshot?.paused ?? false}
        onchange={() => api.togglePause()}
      />
      <div>
        <div class="text-sm font-medium text-zinc-100">Pause Protection</div>
        <div class="text-xs text-zinc-500">Temporarily suspends all automated dimming & OLED care</div>
      </div>
    </div>

    <div class="flex flex-wrap items-center gap-2">
      <button
        type="button"
        onclick={() => api.manualDim(!(snapshot?.manual_dim ?? false))}
        class="rounded-lg border px-3 py-1.5 text-xs font-medium transition {snapshot?.manual_dim
          ? 'border-[#14B8A6] bg-[#14B8A6]/20 text-[#2DD4BF]'
          : 'border-white/10 bg-white/5 text-zinc-200 hover:bg-white/10'}"
      >
        {snapshot?.manual_dim ? 'Undim Now' : 'Dim Now'}
      </button>
      <button
        type="button"
        onclick={() => api.manualBlackout(!(snapshot?.manual_blackout ?? false))}
        class="rounded-lg border px-3 py-1.5 text-xs font-medium transition {snapshot?.manual_blackout
          ? 'border-red-500/60 bg-red-500/20 text-red-300'
          : 'border-white/10 bg-white/5 text-zinc-200 hover:bg-white/10'}"
      >
        {snapshot?.manual_blackout ? 'Exit Blackout' : 'Blackout Now'}
      </button>
      <button
        type="button"
        disabled={!(snapshot?.any_hdr_supported ?? false)}
        onclick={() => api.toggleHdr()}
        class="rounded-lg border border-white/10 bg-white/5 px-3 py-1.5 text-xs font-medium text-zinc-200 transition hover:bg-white/10 disabled:cursor-not-allowed disabled:opacity-40"
      >
        Toggle HDR
      </button>
    </div>
  </div>

  <!-- Live Status Strip -->
  <div class="rounded-xl border border-white/7 bg-[#151820] p-4">
    <div class="mb-3 flex items-center justify-between">
      <h2 class="text-sm font-medium text-zinc-200">Protected Monitor Status</h2>
      {#if snapshot?.active_preset_name}
        <span class="rounded-full bg-[#14B8A6]/15 px-2.5 py-0.5 text-xs text-[#2DD4BF]">
          Preset: {snapshot.active_preset_name}
        </span>
      {/if}
    </div>

    {#if protectedMonitors.length === 0}
      <p class="text-xs text-zinc-500">
        No connected monitors are currently protected. Enable a display in the list above.
      </p>
    {:else}
      <div class="space-y-2">
        {#each protectedMonitors as m}
          {@const badge = phaseBadge(m.phase, m.current_dim_percent)}
          <div class="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-white/7 bg-black/25 px-3.5 py-2.5">
            <div class="min-w-0">
              <div class="text-sm font-medium text-zinc-100">{m.friendly_name}</div>
              <div class="text-xs text-zinc-400">
                Context: <span class="text-zinc-200">{contextLabels[m.context] ?? m.context}</span>
                {#if m.timeout_sec > 0}
                  · Idle {m.idle_sec}s / {m.timeout_sec}s
                {:else}
                  · Idle {m.idle_sec}s
                {/if}
              </div>
            </div>
            <div class="flex items-center gap-2">
              <span class="rounded bg-white/5 px-2 py-0.5 text-[11px] text-zinc-400">
                {m.hdr_enabled ? 'HDR' : 'SDR'}
              </span>
              <span class="rounded-full px-2.5 py-0.5 text-xs font-medium {badge.cls}">
                {badge.text}
              </span>
            </div>
          </div>
        {/each}
      </div>
    {/if}
  </div>
</div>

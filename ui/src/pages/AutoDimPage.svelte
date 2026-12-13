<script lang="ts">
  import type { AppConfig } from '../api/veil';
  import DurationInput from '../components/DurationInput.svelte';
  import SectionHeader from '../components/SectionHeader.svelte';
  import Slider from '../components/Slider.svelte';
  import Toggle from '../components/Toggle.svelte';

  interface Props {
    config: AppConfig;
    onchange: (cfg: AppConfig) => void;
    onreset: () => void;
  }
  let { config, onchange, onreset }: Props = $props();
  let tab = $state<'sdr' | 'hdr'>('sdr');

  function patch(mutator: (c: AppConfig) => void) {
    const next = structuredClone($state.snapshot(config));
    mutator(next);
    onchange(next);
  }

  let activeProfile = $derived(tab === 'hdr' ? config.auto_dim.hdr : config.auto_dim.sdr);
</script>

<div class="space-y-4">
  <SectionHeader
    title="Auto-Dim"
    subtitle="Independent per-monitor idle dimming across Desktop, Games, and Video contexts."
    {onreset}
  />

  <!-- Master Toggle -->
  <div class="flex items-center justify-between gap-4 rounded-xl border border-white/7 bg-[#151820] p-4">
    <div>
      <div class="text-sm font-medium text-zinc-100">Enable Auto-Dim</div>
      <div class="text-xs text-zinc-500">Automatically dim idle protected monitors</div>
    </div>
    <Toggle
      checked={config.auto_dim.enabled}
      onchange={(v) => patch((c) => (c.auto_dim.enabled = v))}
    />
  </div>

  <!-- SDR / HDR Profile Card -->
  <div class="space-y-4 rounded-xl border border-white/7 bg-[#151820] p-4">
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div class="inline-flex rounded-lg border border-white/10 bg-[#0B0C0F] p-0.5">
        <button
          type="button"
          onclick={() => (tab = 'sdr')}
          class="rounded-md px-3 py-1 text-xs font-medium transition {tab === 'sdr'
            ? 'bg-[#14B8A6]/20 text-[#2DD4BF]'
            : 'text-zinc-400 hover:text-zinc-200'}"
        >
          SDR Profile
        </button>
        <button
          type="button"
          disabled={!config.auto_dim.separate_hdr_settings}
          onclick={() => (tab = 'hdr')}
          class="rounded-md px-3 py-1 text-xs font-medium transition disabled:opacity-40 {tab === 'hdr'
            ? 'bg-amber-500/20 text-amber-300'
            : 'text-zinc-400 hover:text-zinc-200'}"
        >
          HDR Profile
        </button>
      </div>

      <div class="flex items-center gap-2.5">
        <span class="text-xs text-zinc-400">Separate HDR Settings</span>
        <Toggle
          checked={config.auto_dim.separate_hdr_settings}
          onchange={(v) =>
            patch((c) => {
              c.auto_dim.separate_hdr_settings = v;
              if (!v) tab = 'sdr';
            })}
        />
      </div>
    </div>

    <div class="flex flex-col gap-2.5 @md:flex-row @md:items-center @md:justify-between @md:gap-4">
      <div class="text-sm text-zinc-200">Dim Level</div>
      <div class="flex flex-wrap items-center gap-3">
        <input
          type="range"
          min={0}
          max={100}
          value={activeProfile.dim_percent}
          oninput={(e) =>
            patch((c) => {
              const v = Number((e.currentTarget as HTMLInputElement).value);
              if (tab === 'hdr') c.auto_dim.hdr.dim_percent = v;
              else c.auto_dim.sdr.dim_percent = v;
            })}
          class="h-1.5 w-44 cursor-pointer appearance-none rounded-lg bg-white/10 @lg:w-52"
        />
        <span class="min-w-14 shrink-0 rounded bg-white/5 px-2 py-0.5 text-center font-mono text-xs tabular-nums text-[#2DD4BF]">
          {activeProfile.dim_percent}%
        </span>
        <button
          type="button"
          onclick={() =>
            patch((c) => {
              const p = tab === 'hdr' ? c.auto_dim.hdr : c.auto_dim.sdr;
              p.dim_percent = p.dim_percent === 100 ? 65 : 100;
            })}
          class="shrink-0 rounded-lg border px-3 py-1.5 text-xs font-medium transition {activeProfile.dim_percent === 100
            ? 'border-[#14B8A6] bg-[#14B8A6]/20 text-[#2DD4BF]'
            : 'border-white/10 bg-white/5 text-zinc-300 hover:bg-white/10'}"
        >
          Blackout (100%)
        </button>
      </div>
    </div>

    <div class="grid grid-cols-1 gap-3 @md:grid-cols-2">
      <DurationInput
        label="Desktop"
        seconds={activeProfile.desktop_sec}
        onchange={(s) =>
          patch((c) => {
            if (tab === 'hdr') c.auto_dim.hdr.desktop_sec = s;
            else c.auto_dim.sdr.desktop_sec = s;
          })}
      />
      <DurationInput
        label="Normal Game"
        seconds={activeProfile.normal_game_sec}
        onchange={(s) =>
          patch((c) => {
            if (tab === 'hdr') c.auto_dim.hdr.normal_game_sec = s;
            else c.auto_dim.sdr.normal_game_sec = s;
          })}
      />
      <DurationInput
        label="Competitive Game"
        seconds={activeProfile.comp_game_sec}
        onchange={(s) =>
          patch((c) => {
            if (tab === 'hdr') c.auto_dim.hdr.comp_game_sec = s;
            else c.auto_dim.sdr.comp_game_sec = s;
          })}
      />
      <DurationInput
        label="Paused Video"
        seconds={activeProfile.movie_paused_sec}
        onchange={(s) =>
          patch((c) => {
            if (tab === 'hdr') c.auto_dim.hdr.movie_paused_sec = s;
            else c.auto_dim.sdr.movie_paused_sec = s;
          })}
      />
    </div>
  </div>

  <!-- Transitions & Pre-Dim -->
  <div class="space-y-4 rounded-xl border border-white/7 bg-[#151820] p-4">
    <h2 class="text-sm font-medium text-zinc-200">Transitions & Pre-Dim</h2>
    <div class="grid grid-cols-1 gap-4 @md:grid-cols-2">
      <Slider
        label="Fade-In Speed"
        value={config.auto_dim.fade_in_ms}
        min={0}
        max={5000}
        step={50}
        unit="ms"
        onchange={(v) => patch((c) => (c.auto_dim.fade_in_ms = v))}
      />
      <Slider
        label="Wake Fade-Out Cap"
        value={config.auto_dim.wake_fade_ms}
        min={0}
        max={1000}
        step={10}
        unit="ms"
        onchange={(v) => patch((c) => (c.auto_dim.wake_fade_ms = v))}
      />
    </div>

    <div class="flex items-center justify-between gap-4 border-t border-white/7 pt-3">
      <div>
        <div class="text-sm text-zinc-200">Gentle Pre-Dim</div>
        <div class="text-xs text-zinc-500">Subtle heads-up dim before full timeout</div>
      </div>
      <Toggle
        checked={config.auto_dim.gentle_pre_dim_enabled}
        onchange={(v) => patch((c) => (c.auto_dim.gentle_pre_dim_enabled = v))}
      />
    </div>

    {#if config.auto_dim.gentle_pre_dim_enabled}
      <div class="grid grid-cols-1 gap-4 @md:grid-cols-2">
        <Slider
          label="Pre-Dim Lead Time"
          value={config.auto_dim.gentle_pre_dim_lead_sec}
          min={1}
          max={30}
          unit="s"
          onchange={(v) => patch((c) => (c.auto_dim.gentle_pre_dim_lead_sec = v))}
        />
        <Slider
          label="Pre-Dim Intensity"
          value={Math.round(config.auto_dim.gentle_pre_dim_ratio * 100)}
          min={10}
          max={90}
          unit="%"
          onchange={(v) => patch((c) => (c.auto_dim.gentle_pre_dim_ratio = v / 100))}
        />
      </div>
    {/if}
  </div>

  <!-- Behavior & Compatibility -->
  <div class="space-y-3 rounded-xl border border-white/7 bg-[#151820] p-4">
    <h2 class="text-sm font-medium text-zinc-200">Behavior & Compatibility</h2>
    <div class="flex items-center justify-between gap-4">
      <div>
        <div class="text-sm text-zinc-200">Wake all protected monitors together</div>
        <div class="text-xs text-zinc-500">Any input on one protected monitor wakes all of them</div>
      </div>
      <Toggle
        checked={config.auto_dim.wake_all_together}
        onchange={(v) => patch((c) => (c.auto_dim.wake_all_together = v))}
      />
    </div>
    <div class="flex items-center justify-between gap-4 border-t border-white/7 pt-3">
      <div>
        <div class="text-sm text-zinc-200">Click or key only wake</div>
        <div class="text-xs text-zinc-500">Mouse movement reveals cursor for 2s; click or keypress wakes</div>
      </div>
      <Toggle
        checked={config.auto_dim.click_only_wake}
        onchange={(v) => patch((c) => (c.auto_dim.click_only_wake = v))}
      />
    </div>
    <div class="flex items-center justify-between gap-4 border-t border-white/7 pt-3">
      <div>
        <div class="text-sm text-zinc-200">Ignore keep-awake display requests (PowerToys Awake, etc.)</div>
        <div class="text-xs text-zinc-500">
          Ignores ES_DISPLAY_REQUIRED; genuine video playback still stays awake via GSMTC & sustained audio
        </div>
      </div>
      <Toggle
        checked={config.auto_dim.ignore_keep_awake}
        onchange={(v) => patch((c) => (c.auto_dim.ignore_keep_awake = v))}
      />
    </div>
  </div>
</div>

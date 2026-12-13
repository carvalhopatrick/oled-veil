<script lang="ts">
  import { api, type AppConfig, type LongIdleMethod } from '../api/veil';
  import DurationInput from '../components/DurationInput.svelte';
  import SectionHeader from '../components/SectionHeader.svelte';
  import type { NavSection } from '../components/Sidebar.svelte';
  import Slider from '../components/Slider.svelte';
  import Toggle from '../components/Toggle.svelte';

  interface Props {
    config: AppConfig;
    onchange: (cfg: AppConfig) => void;
    onreset: () => void;
    onnavigate: (section: NavSection) => void;
  }
  let { config, onchange, onreset, onnavigate }: Props = $props();
  let tab = $state<'sdr' | 'hdr'>('sdr');

  function patch(mutator: (c: AppConfig) => void) {
    const next = structuredClone($state.snapshot(config));
    mutator(next);
    onchange(next);
  }

  let activeProfile = $derived(tab === 'hdr' ? config.auto_dim.hdr : config.auto_dim.sdr);

  const longIdleMethods: { id: LongIdleMethod; label: string; description: string }[] = [
    {
      id: 'ddc_ci',
      label: 'DDC/CI',
      description:
        'Powers off only protected monitors via hardware commands (falls back to blackout if unsupported). Not all displays support DDC/CI.',
    },
    {
      id: 'windows_sleep',
      label: 'Windows Sleep',
      description:
        'Uses Windows Display Sleep to power off all connected monitors system-wide until input resumes.',
    },
    {
      id: 'blackout',
      label: 'Blackout',
      description:
        'Covers protected monitors with a 100% pure-black overlay (pixels off on OLED) for instant wake with no signal loss.',
    },
  ];
</script>

<div class="space-y-4">
  <SectionHeader
    title="Auto-Dim"
    subtitle="Independent per-monitor idle dimming and long-idle display sleep across Desktop, Games, and Video contexts."
    {onreset}
  />

  <!-- Master Toggle -->
  <div class="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-white/7 bg-[#151820] p-4">
    <div>
      <div class="text-sm font-medium text-zinc-100">Enable Auto-Dim</div>
      <div class="text-xs text-zinc-500">Automatically dim idle protected monitors</div>
    </div>
    <div class="flex items-center gap-3">
      <button
        type="button"
        onclick={() => api.testAutoDim()}
        class="rounded-lg border border-white/10 bg-white/5 px-3 py-1.5 text-xs font-medium text-zinc-200 hover:bg-white/10"
      >
        Test
      </button>
      <Toggle
        checked={config.auto_dim.enabled}
        onchange={(v) => patch((c) => (c.auto_dim.enabled = v))}
      />
    </div>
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

    <Slider
      label="Dim Level"
      layout="inline"
      value={activeProfile.dim_percent}
      min={0}
      max={100}
      onchange={(v) =>
        patch((c) => {
          if (tab === 'hdr') c.auto_dim.hdr.dim_percent = v;
          else c.auto_dim.sdr.dim_percent = v;
        })}
    />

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

    <div class="flex flex-wrap items-center justify-between gap-2 border-t border-white/7 pt-3 text-xs text-zinc-400">
      <span>Manage game classifications and per-app overrides</span>
      <button
        type="button"
        onclick={() => onnavigate('presets_rules')}
        class="font-medium text-[#2DD4BF] transition hover:text-[#5EEAD4] hover:underline"
      >
        Presets & Rules →
      </button>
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

  <!-- Long-Idle Display Off -->
  <div class="space-y-4 rounded-xl border border-white/7 bg-[#151820] p-4">
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div>
        <h2 class="text-sm font-medium text-zinc-200">Long-Idle Display Off</h2>
        <p class="mt-0.5 text-xs text-zinc-500">
          Turn off or black out protected displays after extended inactivity
        </p>
      </div>
      <div class="flex items-center gap-3">
        <button
          type="button"
          onclick={() => api.testLongIdle()}
          class="rounded-lg border border-white/10 bg-white/5 px-3 py-1.5 text-xs font-medium text-zinc-200 hover:bg-white/10"
        >
          Test
        </button>
        <Toggle
          checked={config.oled_care.long_idle_off_enabled}
          onchange={(v) => patch((c) => (c.oled_care.long_idle_off_enabled = v))}
        />
      </div>
    </div>

    <div class="space-y-2">
      <div class="text-xs font-medium text-zinc-400">Display Off Method</div>
      <div class="grid grid-cols-1 gap-2.5 @lg:grid-cols-3">
        {#each longIdleMethods as method}
          {@const selected = config.oled_care.long_idle_off_method === method.id}
          <button
            type="button"
            onclick={() => patch((c) => (c.oled_care.long_idle_off_method = method.id))}
            class="flex flex-col gap-1 rounded-lg border p-3 text-left transition {selected
              ? 'border-[#14B8A6]/60 bg-[#14B8A6]/10'
              : 'border-white/7 bg-black/20 hover:border-white/15 hover:bg-white/5'}"
          >
            <div class="flex items-center justify-between gap-2">
              <span class="text-xs font-semibold {selected ? 'text-[#2DD4BF]' : 'text-zinc-200'}">
                {method.label}
              </span>
              <span
                class="h-2 w-2 rounded-full {selected
                  ? 'bg-[#14B8A6] shadow-[0_0_6px_#14B8A6]'
                  : 'bg-white/15'}"
              ></span>
            </div>
            <p class="text-[11px] leading-relaxed text-zinc-400">{method.description}</p>
          </button>
        {/each}
      </div>
    </div>

    <Slider
      label={config.oled_care.long_idle_off_method === 'windows_sleep'
        ? 'Global Idle Delay'
        : 'Idle Delay'}
      layout="inline"
      value={config.oled_care.long_idle_off_min}
      min={1}
      max={120}
      unit=" min"
      onchange={(v) => patch((c) => (c.oled_care.long_idle_off_min = v))}
    />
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

<script lang="ts">
  import { api, type AppConfig, type LiveSnapshot } from '../api/veil';
  import SectionHeader from '../components/SectionHeader.svelte';
  import Slider from '../components/Slider.svelte';
  import Toggle from '../components/Toggle.svelte';

  interface Props {
    config: AppConfig;
    snapshot: LiveSnapshot | null;
    onchange: (cfg: AppConfig) => void;
    onreset: () => void;
  }
  let { config, snapshot, onchange, onreset }: Props = $props();

  function patch(mutator: (c: AppConfig) => void) {
    const next = structuredClone($state.snapshot(config));
    mutator(next);
    onchange(next);
  }

  let connectedCount = $derived((snapshot?.monitors ?? []).filter((m) => m.connected).length);
  let protectedConnectedCount = $derived(
    (snapshot?.monitors ?? []).filter((m) => m.connected && m.protected).length
  );

  let scopeSummary = $derived.by(() => {
    if (connectedCount > 0 && protectedConnectedCount >= connectedCount) {
      return 'Uses Windows Display Sleep (all monitors protected)';
    }
    return `Uses DDC/CI per-monitor off + blackout fallback (${protectedConnectedCount} of ${connectedCount} monitors protected)`;
  });

  let prPct = $derived(Math.min(100, Math.round(snapshot?.pixel_refresh_percent ?? 0)));
  let prColor = $derived(
    snapshot?.pixel_refresh_status === 'overdue'
      ? 'bg-red-500'
      : snapshot?.pixel_refresh_status === 'warning'
        ? 'bg-amber-500'
        : 'bg-[#14B8A6]'
  );
</script>

<div class="space-y-4">
  <SectionHeader
    title="OLED Care"
    subtitle="Protect against static desktop icons, idle cursors, long-idle burn-in, and track pixel refresh cycles."
    {onreset}
  />

  <!-- Desktop Icons & Cursor -->
  <div class="space-y-4 rounded-xl border border-white/7 bg-[#151820] p-4">
    <h2 class="text-sm font-medium text-zinc-200">Desktop Icons & Cursor</h2>

    <div class="flex items-center justify-between gap-4">
      <div>
        <div class="text-sm text-zinc-200">Hide desktop icons on idle</div>
        <div class="text-xs text-zinc-500">
          Note: Windows shares one unified desktop icon list across monitors
        </div>
      </div>
      <Toggle
        checked={config.oled_care.hide_desktop_icons}
        onchange={(v) => patch((c) => (c.oled_care.hide_desktop_icons = v))}
      />
    </div>

    <div class="flex items-center justify-between gap-4 border-t border-white/7 pt-3">
      <div>
        <div class="text-sm text-zinc-200">Hide mouse cursor on idle</div>
        <div class="text-xs text-zinc-500">
          Triggers only when cursor rests on a protected monitor (restores on movement)
        </div>
      </div>
      <Toggle
        checked={config.oled_care.hide_cursor}
        onchange={(v) => patch((c) => (c.oled_care.hide_cursor = v))}
      />
    </div>

    <div class="border-t border-white/7 pt-3">
      <Slider
        label="Desktop & Cursor Idle Delay"
        layout="inline"
        value={config.oled_care.desktop_cursor_idle_sec}
        min={0}
        max={120}
        unit="s"
        hint="0 = disabled"
        onchange={(v) => patch((c) => (c.oled_care.desktop_cursor_idle_sec = v))}
      />
    </div>
  </div>

  <!-- Long-Idle Display Off -->
  <div class="space-y-4 rounded-xl border border-white/7 bg-[#151820] p-4">
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div>
        <h2 class="text-sm font-medium text-zinc-200">Long-Idle Display Off</h2>
        <p class="mt-0.5 text-xs text-[#2DD4BF]">{scopeSummary}</p>
      </div>
      <div class="flex items-center gap-3">
        <button
          type="button"
          onclick={() => api.testLongIdle()}
          class="rounded-lg border border-white/10 bg-white/5 px-3 py-1.5 text-xs text-zinc-200 hover:bg-white/10"
        >
          Test
        </button>
        <Toggle
          checked={config.oled_care.long_idle_off_enabled}
          onchange={(v) => patch((c) => (c.oled_care.long_idle_off_enabled = v))}
        />
      </div>
    </div>

    <Slider
      label="Global Idle Delay"
      layout="inline"
      value={config.oled_care.long_idle_off_min}
      min={1}
      max={120}
      unit=" min"
      onchange={(v) => patch((c) => (c.oled_care.long_idle_off_min = v))}
    />
  </div>

  <!-- Pixel Refresh Reminder -->
  <div class="space-y-4 rounded-xl border border-white/7 bg-[#151820] p-4">
    <div class="flex items-center justify-between gap-4">
      <div>
        <h2 class="text-sm font-medium text-zinc-200">Pixel Refresh Reminder</h2>
        <p class="text-xs text-zinc-500">
          Accumulates active screen-on time while protected displays are awake
        </p>
      </div>
      <Toggle
        checked={config.oled_care.pixel_refresh_enabled}
        onchange={(v) => patch((c) => (c.oled_care.pixel_refresh_enabled = v))}
      />
    </div>

    <div class="space-y-2 rounded-lg border border-white/7 bg-black/25 p-3">
      <div class="flex items-center justify-between text-xs">
        <span class="text-zinc-300">
          {snapshot?.pixel_refresh_elapsed ?? '0h 0m'} / {snapshot?.pixel_refresh_target ?? '4h 0m'}
        </span>
        <button
          type="button"
          onclick={() => api.markPixelRefreshed()}
          class="rounded bg-[#14B8A6]/20 px-2.5 py-1 text-xs font-medium text-[#2DD4BF] hover:bg-[#14B8A6]/30"
        >
          Mark Pixel Refreshed
        </button>
      </div>
      <div class="h-2 w-full overflow-hidden rounded-full bg-white/10">
        <div class="h-full transition-all {prColor}" style="width: {prPct}%"></div>
      </div>
    </div>

    <div class="flex flex-col gap-2.5 @md:flex-row @md:items-center @md:justify-between @md:gap-4">
      <div class="min-w-0">
        <div class="text-sm text-zinc-200">Reminder Interval</div>
        <div class="text-xs text-zinc-500">Alert after cumulative protected screen-on time</div>
      </div>
      <div class="flex flex-wrap items-center gap-2">
        <label class="flex w-20 items-center gap-1 rounded border border-white/10 bg-[#0B0C0F] px-2 py-1">
          <input
            type="number"
            min="0"
            max="30"
            value={config.oled_care.pixel_refresh_days}
            oninput={(e) =>
              patch((c) => (c.oled_care.pixel_refresh_days = Number((e.currentTarget as HTMLInputElement).value)))}
            class="w-full bg-transparent text-right text-sm tabular-nums text-zinc-100 focus:outline-none"
          />
          <span class="text-xs text-zinc-500">d</span>
        </label>
        <label class="flex w-20 items-center gap-1 rounded border border-white/10 bg-[#0B0C0F] px-2 py-1">
          <input
            type="number"
            min="0"
            max="23"
            value={config.oled_care.pixel_refresh_hours}
            oninput={(e) =>
              patch((c) => (c.oled_care.pixel_refresh_hours = Number((e.currentTarget as HTMLInputElement).value)))}
            class="w-full bg-transparent text-right text-sm tabular-nums text-zinc-100 focus:outline-none"
          />
          <span class="text-xs text-zinc-500">h</span>
        </label>
        <label class="flex w-20 items-center gap-1 rounded border border-white/10 bg-[#0B0C0F] px-2 py-1">
          <input
            type="number"
            min="0"
            max="59"
            value={config.oled_care.pixel_refresh_minutes}
            oninput={(e) =>
              patch((c) => (c.oled_care.pixel_refresh_minutes = Number((e.currentTarget as HTMLInputElement).value)))}
            class="w-full bg-transparent text-right text-sm tabular-nums text-zinc-100 focus:outline-none"
          />
          <span class="text-xs text-zinc-500">m</span>
        </label>
      </div>
    </div>

    <div class="flex flex-wrap items-center justify-between gap-3 border-t border-white/7 pt-3">
      <span class="text-sm text-zinc-200">Alert Style (silent, no sound)</span>
      <div class="inline-flex rounded-lg border border-white/10 bg-[#0B0C0F] p-0.5">
        <button
          type="button"
          onclick={() => patch((c) => (c.oled_care.pixel_refresh_alert_style = 'toast'))}
          class="rounded-md px-3 py-1 text-xs font-medium {config.oled_care
            .pixel_refresh_alert_style === 'toast'
            ? 'bg-[#14B8A6]/20 text-[#2DD4BF]'
            : 'text-zinc-400'}"
        >
          Windows Toast
        </button>
        <button
          type="button"
          onclick={() => patch((c) => (c.oled_care.pixel_refresh_alert_style = 'popup'))}
          class="rounded-md px-3 py-1 text-xs font-medium {config.oled_care
            .pixel_refresh_alert_style === 'popup'
            ? 'bg-[#14B8A6]/20 text-[#2DD4BF]'
            : 'text-zinc-400'}"
        >
          Popup Window
        </button>
      </div>
    </div>
  </div>
</div>

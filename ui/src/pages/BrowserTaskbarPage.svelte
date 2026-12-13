<script lang="ts">
  import { api, type AppConfig } from '../api/veil';
  import SectionHeader from '../components/SectionHeader.svelte';
  import Slider from '../components/Slider.svelte';
  import Toggle from '../components/Toggle.svelte';

  interface Props {
    config: AppConfig;
    onchange: (cfg: AppConfig) => void;
    onreset: () => void;
  }
  let { config, onchange, onreset }: Props = $props();
  let overridesOpen = $state(false);
  let newExe = $state('firefox.exe');

  function patch(mutator: (c: AppConfig) => void) {
    const next = structuredClone($state.snapshot(config));
    mutator(next);
    onchange(next);
  }

  function addOverride() {
    const key = newExe.trim().toLowerCase();
    if (!key) return;
    patch((c) => {
      if (!c.browser.overrides[key]) {
        c.browser.overrides[key] = { height_px: 90, feather_px: -1, left_px: -1, right_px: 0 };
      }
    });
  }
</script>

<div class="space-y-4">
  <SectionHeader
    title="Browser & Taskbar"
    subtitle="Dim static browser toolbars, vertical sidebars, and Windows taskbars on protected monitors."
    {onreset}
  />

  <!-- Browser Dimming Card -->
  <div class="space-y-4 rounded-xl border border-white/7 bg-[#151820] p-4">
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div>
        <h2 class="text-sm font-medium text-zinc-100">Browser Toolbar & Sidebar Dimming</h2>
        <p class="text-xs text-zinc-500">Wakes instantly on hover, popup menu, or address bar focus</p>
      </div>
      <div class="flex items-center gap-3">
        <button
          type="button"
          onclick={() => api.testBrowserDim()}
          class="rounded-lg border border-white/10 bg-white/5 px-3 py-1.5 text-xs font-medium text-zinc-200 hover:bg-white/10"
        >
          Test Dim (3s)
        </button>
        <Toggle
          checked={config.browser.enabled}
          onchange={(v) => patch((c) => (c.browser.enabled = v))}
        />
      </div>
    </div>

    <div class="grid grid-cols-1 gap-4 @md:grid-cols-2 @xl:grid-cols-3">
      <Slider
        label="Idle Delay"
        value={config.browser.delay_sec}
        min={1}
        max={60}
        unit="s"
        onchange={(v) => patch((c) => (c.browser.delay_sec = v))}
      />
      <Slider
        label="Dim Level"
        value={config.browser.dim_percent}
        min={0}
        max={100}
        unit="%"
        onchange={(v) => patch((c) => (c.browser.dim_percent = v))}
      />
      <Slider
        label="Fade-In Speed"
        value={config.browser.fade_in_ms}
        min={0}
        max={3000}
        step={50}
        unit="ms"
        onchange={(v) => patch((c) => (c.browser.fade_in_ms = v))}
      />
    </div>

    <div class="space-y-2.5 border-t border-white/7 pt-3">
      <div class="flex items-center justify-between gap-4">
        <span class="text-sm text-zinc-200">Only while a video is playing on this monitor</span>
        <Toggle
          checked={config.browser.only_when_video_playing}
          onchange={(v) => patch((c) => (c.browser.only_when_video_playing = v))}
        />
      </div>
      <div class="flex items-center justify-between gap-4">
        <span class="text-sm text-zinc-200">Only when the browser window is maximized</span>
        <Toggle
          checked={config.browser.only_when_maximized}
          onchange={(v) => patch((c) => (c.browser.only_when_maximized = v))}
        />
      </div>
      <div class="flex items-center justify-between gap-4">
        <span class="text-sm text-zinc-200">Also dim vertical tabs & sidebars</span>
        <Toggle
          checked={config.browser.dim_sidebars}
          onchange={(v) => patch((c) => (c.browser.dim_sidebars = v))}
        />
      </div>
      <div class="flex items-center justify-between gap-4">
        <span class="text-sm text-zinc-200">Force fallback height (skip auto measurement)</span>
        <Toggle
          checked={config.browser.force_fallback_height}
          onchange={(v) => patch((c) => (c.browser.force_fallback_height = v))}
        />
      </div>
    </div>

    <div class="grid grid-cols-1 gap-4 border-t border-white/7 pt-3 @md:grid-cols-2">
      <Slider
        label="Fallback Height (at 100% DPI)"
        value={config.browser.fallback_height_px}
        min={30}
        max={250}
        unit="px"
        onchange={(v) => patch((c) => (c.browser.fallback_height_px = v))}
      />
      <Slider
        label="Bottom Edge Feather"
        value={config.browser.default_feather_px}
        min={0}
        max={40}
        unit="px"
        onchange={(v) => patch((c) => (c.browser.default_feather_px = v))}
      />
    </div>

    <!-- Per-Browser Overrides -->
    <div class="border-t border-white/7 pt-3">
      <button
        type="button"
        onclick={() => (overridesOpen = !overridesOpen)}
        class="text-xs font-medium text-[#2DD4BF] hover:underline"
      >
        {overridesOpen ? '▾ Hide Per-Browser Overrides' : '▸ Per-Browser Overrides'} ({Object.keys(
          config.browser.overrides
        ).length})
      </button>

      {#if overridesOpen}
        <div class="mt-3 space-y-2">
          <div class="flex flex-wrap items-center gap-2">
            <input
              type="text"
              bind:value={newExe}
              placeholder="e.g. firefox.exe"
              class="w-48 max-w-full rounded border border-white/10 bg-[#0B0C0F] px-2.5 py-1 text-xs text-zinc-100"
            />
            <button
              type="button"
              onclick={addOverride}
              class="rounded bg-[#14B8A6]/20 px-2.5 py-1 text-xs text-[#2DD4BF] hover:bg-[#14B8A6]/30"
            >
              Add Override
            </button>
          </div>
          {#each Object.entries(config.browser.overrides) as [exe, ovr]}
            <div class="flex flex-wrap items-center justify-between gap-2.5 rounded-lg border border-white/7 bg-black/25 px-3 py-2 text-xs">
              <span class="min-w-28 truncate font-mono text-zinc-200">{exe}</span>
              <div class="flex flex-wrap items-center gap-2.5">
                <label class="flex items-center gap-1 text-zinc-400">
                  H
                  <input
                    type="number"
                    value={ovr.height_px}
                    oninput={(e) =>
                      patch((c) => (c.browser.overrides[exe].height_px = Number((e.currentTarget as HTMLInputElement).value)))}
                    class="w-16 rounded border border-white/10 bg-[#0B0C0F] px-1.5 py-0.5 text-right tabular-nums text-zinc-100"
                  />
                </label>
                <label class="flex items-center gap-1 text-zinc-400">
                  F
                  <input
                    type="number"
                    value={ovr.feather_px}
                    oninput={(e) =>
                      patch((c) => (c.browser.overrides[exe].feather_px = Number((e.currentTarget as HTMLInputElement).value)))}
                    class="w-16 rounded border border-white/10 bg-[#0B0C0F] px-1.5 py-0.5 text-right tabular-nums text-zinc-100"
                  />
                </label>
                <label class="flex items-center gap-1 text-zinc-400">
                  L
                  <input
                    type="number"
                    value={ovr.left_px}
                    oninput={(e) =>
                      patch((c) => (c.browser.overrides[exe].left_px = Number((e.currentTarget as HTMLInputElement).value)))}
                    class="w-16 rounded border border-white/10 bg-[#0B0C0F] px-1.5 py-0.5 text-right tabular-nums text-zinc-100"
                  />
                </label>
                <label class="flex items-center gap-1 text-zinc-400">
                  R
                  <input
                    type="number"
                    value={ovr.right_px}
                    oninput={(e) =>
                      patch((c) => (c.browser.overrides[exe].right_px = Number((e.currentTarget as HTMLInputElement).value)))}
                    class="w-16 rounded border border-white/10 bg-[#0B0C0F] px-1.5 py-0.5 text-right tabular-nums text-zinc-100"
                  />
                </label>
              </div>
              <button
                type="button"
                onclick={() => patch((c) => delete c.browser.overrides[exe])}
                class="shrink-0 text-zinc-500 hover:text-red-400"
              >
                Delete
              </button>
            </div>
          {/each}
        </div>
      {/if}
    </div>
  </div>

  <!-- Taskbar Protection Card -->
  <div class="space-y-4 rounded-xl border border-white/7 bg-[#151820] p-4">
    <div class="flex items-center justify-between gap-4">
      <div>
        <h2 class="text-sm font-medium text-zinc-100">Taskbar Protection</h2>
        <p class="text-xs text-zinc-500">Applies to taskbars on protected monitors</p>
      </div>
      <Toggle
        checked={config.taskbar.dim_enabled}
        onchange={(v) => patch((c) => (c.taskbar.dim_enabled = v))}
      />
    </div>

    <div class="flex items-center justify-between gap-4">
      <span class="text-sm text-zinc-200">Dim Style</span>
      <div class="inline-flex rounded-lg border border-white/10 bg-[#0B0C0F] p-0.5">
        <button
          type="button"
          onclick={() => patch((c) => (c.taskbar.style = 'darken'))}
          class="rounded-md px-3 py-1 text-xs font-medium {config.taskbar.style === 'darken'
            ? 'bg-[#14B8A6]/20 text-[#2DD4BF]'
            : 'text-zinc-400'}"
        >
          Darken
        </button>
        <button
          type="button"
          onclick={() => patch((c) => (c.taskbar.style = 'transparent'))}
          class="rounded-md px-3 py-1 text-xs font-medium {config.taskbar.style === 'transparent'
            ? 'bg-[#14B8A6]/20 text-[#2DD4BF]'
            : 'text-zinc-400'}"
        >
          Transparent
        </button>
      </div>
    </div>

    <Slider
      label="Taskbar Dim Level"
      layout="inline"
      value={config.taskbar.dim_percent}
      min={0}
      max={100}
      onchange={(v) => patch((c) => (c.taskbar.dim_percent = v))}
    />

    <div class="flex items-center justify-between gap-4 border-t border-white/7 pt-3">
      <span class="text-sm text-zinc-200">Undim on hover</span>
      <Toggle
        checked={config.taskbar.undim_on_hover}
        onchange={(v) => patch((c) => (c.taskbar.undim_on_hover = v))}
      />
    </div>

    <div class="flex items-center justify-between gap-4 border-t border-white/7 pt-3">
      <div>
        <div class="text-sm text-zinc-200">Auto-hide Windows taskbar</div>
        <div class="text-xs text-zinc-500">Note: Windows taskbar auto-hide is a system-wide setting</div>
      </div>
      <Toggle
        checked={config.taskbar.auto_hide}
        onchange={(v) => patch((c) => (c.taskbar.auto_hide = v))}
      />
    </div>
  </div>
</div>

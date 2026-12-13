<script lang="ts">
  import type { AppConfig } from '../api/veil';
  import SectionHeader from '../components/SectionHeader.svelte';
  import Slider from '../components/Slider.svelte';
  import Toggle from '../components/Toggle.svelte';

  interface Props {
    config: AppConfig;
    onchange: (cfg: AppConfig) => void;
    onreset: () => void;
  }
  let { config, onchange, onreset }: Props = $props();

  function patch(mutator: (c: AppConfig) => void) {
    const next = structuredClone($state.snapshot(config));
    mutator(next);
    onchange(next);
  }
</script>

<div class="space-y-4">
  <SectionHeader
    title="Taskbar & Desktop"
    subtitle="Protect against static Windows taskbars, desktop icons, and idle mouse cursors."
    {onreset}
  />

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
</div>

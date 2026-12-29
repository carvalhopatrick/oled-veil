<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { api, type AppConfig, type LiveSnapshot } from './api/veil';
  import Sidebar, { type NavSection } from './components/Sidebar.svelte';
  import MonitorsPage from './pages/MonitorsPage.svelte';
  import AutoDimPage from './pages/AutoDimPage.svelte';
  import BrowserPage from './pages/BrowserPage.svelte';
  import TaskbarDesktopPage from './pages/TaskbarDesktopPage.svelte';
  import ZonesPage from './pages/ZonesPage.svelte';
  import ImageAdjustmentsPage from './pages/ImageAdjustmentsPage.svelte';
  import OledCarePage from './pages/OledCarePage.svelte';
  import PresetsRulesPage from './pages/PresetsRulesPage.svelte';
  import HotkeysSystemPage from './pages/HotkeysSystemPage.svelte';
  import AboutUpdatesPage from './pages/AboutUpdatesPage.svelte';

  let activeSection = $state<NavSection>('monitors');
  let config = $state<AppConfig | null>(null);
  let snapshot = $state<LiveSnapshot | null>(null);
  let saveTimer: ReturnType<typeof setTimeout> | null = null;
  let hasUpdate = $derived(
    Boolean(config?.system.notify_updates && snapshot?.update_status.state === 'update_available'),
  );

  const MIN_SPLASH_MS = 220;

  function dismissSplash() {
    const splash = document.getElementById('veil-splash');
    if (!splash || splash.dataset.dismissing) return;
    splash.dataset.dismissing = '1';

    const remaining = Math.max(0, MIN_SPLASH_MS - performance.now());
    const startFade = () => {
      requestAnimationFrame(() => {
        splash.classList.add('veil-splash-exit');
        let cleaned = false;
        const cleanup = () => {
          if (cleaned) return;
          cleaned = true;
          splash.remove();
        };
        splash.addEventListener('transitionend', cleanup, { once: true });
        setTimeout(cleanup, 320);
      });
    };

    if (remaining > 0) {
      setTimeout(startFade, remaining);
    } else {
      startFade();
    }
  }

  onMount(() => {
    let unlistenTick: (() => void) | null = null;
    let unlistenCfg: (() => void) | null = null;

    Promise.all([api.getConfig(), api.getLiveSnapshot()])
      .then(async ([cfg, snap]) => {
        config = cfg;
        snapshot = snap;
        await tick();
      })
      .catch((err) => {
        console.error('Failed to load initial OLED Veil state:', err);
      })
      .finally(() => {
        dismissSplash();
      });

    api.onStatusTick((snap) => (snapshot = snap)).then((u) => (unlistenTick = u));
    api
      .onConfigChanged(async () => {
        config = await api.getConfig();
      })
      .then((u) => (unlistenCfg = u));

    return () => {
      unlistenTick?.();
      unlistenCfg?.();
    };
  });

  function handleConfigChange(next: AppConfig) {
    config = next;
    if (saveTimer) clearTimeout(saveTimer);
    saveTimer = setTimeout(() => {
      api.updateConfig(next);
    }, 60);
  }
</script>

<div class="flex h-full w-full overflow-hidden bg-[#0B0C0F] text-zinc-100">
  <Sidebar active={activeSection} {snapshot} {hasUpdate} onselect={(s) => (activeSection = s)} />

  <main class="flex-1 overflow-y-auto overflow-x-hidden p-6">
    {#if !config}
      <div class="flex h-full items-center justify-center text-sm text-zinc-500">
        Loading OLED Veil configuration…
      </div>
    {:else}
      <div class="@container mx-auto w-full {activeSection === 'zones' ? 'max-w-5xl' : 'max-w-4xl'}">
        {#if activeSection === 'monitors'}
          <MonitorsPage
            {config}
            {snapshot}
            onchange={handleConfigChange}
            onreset={() => api.resetSection('monitors')}
          />
        {:else if activeSection === 'auto_dim'}
          <AutoDimPage
            {config}
            onchange={handleConfigChange}
            onreset={() => api.resetSection('auto_dim')}
            onnavigate={(s) => (activeSection = s)}
          />
        {:else if activeSection === 'browser'}
          <BrowserPage
            {config}
            onchange={handleConfigChange}
            onreset={() => api.resetSection('browser')}
          />
        {:else if activeSection === 'taskbar_desktop'}
          <TaskbarDesktopPage
            {config}
            onchange={handleConfigChange}
            onreset={() => api.resetSection('taskbar_desktop')}
          />
        {:else if activeSection === 'zones'}
          <ZonesPage
            {config}
            onchange={handleConfigChange}
            onreset={() => api.resetSection('zones')}
          />
        {:else if activeSection === 'image_adjustments'}
          <ImageAdjustmentsPage
            {config}
            {snapshot}
            onchange={handleConfigChange}
            onreset={() => api.resetSection('image_adjustments')}
          />
        {:else if activeSection === 'oled_care'}
          <OledCarePage
            {config}
            {snapshot}
            onchange={handleConfigChange}
            onreset={() => api.resetSection('oled_care')}
          />
        {:else if activeSection === 'presets_rules'}
          <PresetsRulesPage
            {config}
            {snapshot}
            onchange={handleConfigChange}
            onreset={() => api.resetSection('presets_rules')}
          />
        {:else if activeSection === 'hotkeys_system'}
          <HotkeysSystemPage
            {config}
            {snapshot}
            onchange={handleConfigChange}
            onreset={() => api.resetSection('hotkeys_system')}
          />
        {:else if activeSection === 'about_updates'}
          <AboutUpdatesPage {config} {snapshot} onchange={handleConfigChange} />
        {/if}
      </div>
    {/if}
  </main>
</div>

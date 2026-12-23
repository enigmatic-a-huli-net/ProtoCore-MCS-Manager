<script lang="ts">
  import { onDestroy } from "svelte";
  import { ask, open as pickFile } from "@tauri-apps/plugin-dialog";
  import Icon from "./Icon.svelte";
  import Console from "./tabs/Console.svelte";
  import Diagnostics from "./tabs/Diagnostics.svelte";
  import Proot from "./tabs/Proot.svelte";
  import Mods from "./tabs/Mods.svelte";
  import Plugins from "./tabs/Plugins.svelte";
  import Backups from "./tabs/Backups.svelte";
  import Launch from "./tabs/Launch.svelte";
  import Configs from "./tabs/Configs.svelte";
  import Reports from "./tabs/Reports.svelte";
  import Schedule from "./tabs/Schedule.svelte";
  import Network from "./tabs/Network.svelte";
  import Players from "./tabs/Players.svelte";
  import Optimize from "./tabs/Optimize.svelte";
  import { api, bytes, CORE_LABEL, supportsMods, supportsPlugins, type Metrics, type ServerEntry } from "../lib/api";
  import { app, status, t, toast, fail, startServer, type Tab } from "../lib/store.svelte";
  import type { Key } from "../lib/i18n";

  let { server }: { server: ServerEntry } = $props();

  const st = $derived(status(server.id));
  const live = $derived(st.status === "running" || st.status === "starting" || st.status === "stopping");
  const busy = $derived(app.backup[server.id]);
  const tps = $derived(st.status === "running" ? app.tps[server.id] : undefined);

  let metrics = $state<Metrics | null>(null);
  let uptime = $state(0);

  // Метрики опрашиваются только пока сервер работает и окно видно
  const timer = setInterval(async () => {
    if (!live || document.hidden) return;
    try {
      metrics = await api.metrics(server.id);
    } catch {
      /* сервер мог как раз завершиться */
    }
  }, 2000);
  let tick = setInterval(() => live && uptime++, 1000);
  $effect(() => {
    uptime = st.uptime;
    if (!live) metrics = null;
  });
  onDestroy(() => {
    clearInterval(timer);
    clearInterval(tick);
  });

  function fmtUptime(s: number) {
    const [H, M, S] = app.config?.language === "en" ? ["h", "min", "s"] : ["ч", "мин", "с"];
    const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60);
    return h ? `${h} ${H} ${m} ${M}` : `${m} ${M} ${s % 60} ${S}`;
  }

  async function kill() {
    if (await ask(t("confirm.kill"), { kind: "warning" })) api.kill(server.id).catch(fail);
  }

  const simple = $derived(!!app.config?.simple_mode);
  async function toggleSimple() {
    const on = !simple;
    try {
      await api.setSimpleMode(on);
      if (app.config) app.config.simple_mode = on;
    } catch (e) {
      fail(e);
    }
  }
  // колесо мыши прокручивает строку вкладок по горизонтали
  function wheel(e: WheelEvent) {
    const el = e.currentTarget as HTMLElement;
    if (el.scrollWidth > el.clientWidth && Math.abs(e.deltaY) > Math.abs(e.deltaX)) {
      el.scrollLeft += e.deltaY;
      e.preventDefault();
    }
  }

  // ---------- иконка сервера (server-icon.png в папке сервера)
  let iconMenu = $state(false);
  async function changeIcon() {
    iconMenu = false;
    const f = await pickFile({ filters: [{ name: "Image", extensions: ["png", "jpg", "jpeg", "webp", "gif", "bmp"] }] });
    if (typeof f !== "string") return;
    try {
      const uri = await api.setServerIcon(server.id, f);
      if (uri) app.icons[server.id] = uri;
      toast(t("icon.hint"), "ok");
    } catch (e) {
      fail(e);
    }
  }
  async function removeIcon() {
    iconMenu = false;
    try {
      const uri = await api.removeServerIcon(server.id);
      if (uri) app.icons[server.id] = uri;
      else delete app.icons[server.id];
    } catch (e) {
      fail(e);
    }
  }

  const tabs = $derived(
    [
      { id: "console", icon: "terminal", show: true },
      { id: "players", icon: "user", show: server.core !== "unknown" },
      { id: "network", icon: "link", show: !simple },
      { id: "diag", icon: "alert", show: true },
      { id: "proot", icon: "spark", show: true },
      { id: "mods", icon: "puzzle", show: supportsMods(server.core) || server.core === "unknown" },
      { id: "plugins", icon: "plug", show: supportsPlugins(server.core) },
      { id: "backups", icon: "archive", show: true },
      { id: "reports", icon: "alert", show: server.core !== "vanilla" && server.core !== "unknown" },
      { id: "schedule", icon: "restart", show: !simple },
      { id: "optimize", icon: "rocket", show: !simple },
      { id: "launch", icon: "sliders", show: true },
      { id: "properties", icon: "file", show: true },
    ].filter((x) => x.show) as { id: Tab; icon: string }[],
  );

  $effect(() => {
    if (!tabs.some((x) => x.id === app.tab)) app.tab = "console";
  });
</script>

<section class="view">
  <header class="hdr">
    <div class="core-badge {st.status}">
      <span class="ring"></span>
      <button class="glyph" class:has={!!app.icons[server.id]} title={`${t(`status.${st.status}` as Key)} · ${t("icon.change")}`} onclick={() => (iconMenu = !iconMenu)}>
        {#if app.icons[server.id]}<img src={app.icons[server.id]} alt="" />{:else}{CORE_LABEL[server.core].slice(0, 2)}{/if}
        <span class="edit"><Icon name="settings" size={12} /></span>
      </button>
      {#if iconMenu}
        <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
        <div class="menu-veil" onclick={() => (iconMenu = false)}></div>
        <div class="icon-menu">
          <button onclick={changeIcon}><Icon name="folder" size={13} />{t("icon.change")}</button>
          {#if app.icons[server.id]}<button onclick={removeIcon}><Icon name="trash" size={13} />{t("icon.remove")}</button>{/if}
          <p>{t("icon.hint")}</p>
        </div>
      {/if}
    </div>

    <div class="ident">
      <div class="row">
        <h1>{server.name}</h1>
        <span class="chip {st.status === 'running' ? 'ok' : st.status === 'crashed' ? 'err' : live ? 'warn' : ''}">
          {t(`status.${st.status}` as Key)}
        </span>
      </div>
      <div class="row muted sub">
        <span>{CORE_LABEL[server.core]} {server.loader_version}</span>
        <span>Minecraft {server.mc_version || "?"}</span>
        <button class="path" onclick={() => api.openPath(server.path).catch(fail)} title={t("act.openFolder")}>
          <Icon name="folder" size={13} />{server.path}
        </button>
      </div>
    </div>

    <div class="stats">
      <div><span>{t("hdr.players")}</span><b>{live ? st.players.length : "—"}</b></div>
      <div title={tps?.mspt != null ? t("hdr.mspt", { v: tps.mspt.toFixed(1) }) : ""}>
        <span>{t("hdr.tps")}</span>
        <b class:tps-ok={tps && tps.tps >= 19.5} class:tps-mid={tps && tps.tps >= 15 && tps.tps < 19.5} class:tps-bad={tps && tps.tps < 15}>{tps ? tps.tps.toFixed(1) : "—"}</b>
      </div>
      <div><span>{t("hdr.ram")}</span><b>{metrics ? bytes(metrics.ram_bytes) : "—"}</b></div>
      <div><span>{t("hdr.cpu")}</span><b>{metrics ? `${Math.round(metrics.cpu / Math.max(1, metrics.cores))}%` : "—"}</b></div>
      <div><span>{t("hdr.uptime")}</span><b>{live ? fmtUptime(uptime) : "—"}</b></div>
    </div>

    <div class="actions">
      {#if !live}
        <button class="btn primary" disabled={!!busy} onclick={() => startServer(server.id)}>
          <Icon name="play" size={14} />{t("act.start")}
        </button>
      {:else}
        <button class="btn" disabled={st.status === "stopping"} onclick={() => api.restart(server.id).catch(fail)}>
          <Icon name="restart" size={15} />{t("act.restart")}
        </button>
        {#if st.status === "stopping"}
          <button class="btn danger solid" onclick={kill}><Icon name="skull" size={15} />{t("act.kill")}</button>
        {:else}
          <button class="btn danger" onclick={() => api.stop(server.id).catch(fail)}>
            <Icon name="stop" size={13} />{t("act.stop")}
          </button>
        {/if}
      {/if}
    </div>
  </header>

  {#if busy}
    <div class="progress">
      <div class="bar" style:width={`${Math.round((busy.progress?.percent ?? 0) * 100)}%`}></div>
      <span>
        {busy.phase === "restore" ? t("bk.restoring") : t("bk.progress", { p: Math.round((busy.progress?.percent ?? 0) * 100) })}
      </span>
    </div>
  {/if}

  <div class="tabsbar">
  <nav class="tabs" onwheel={wheel}>
    {#each tabs as tb (tb.id)}
      <button class:active={app.tab === tb.id} onclick={() => (app.tab = tb.id)}>
        <Icon name={tb.icon} size={15} />{t(`tab.${tb.id}` as Key)}
      </button>
    {/each}
  </nav>
  <button class="mode" title={t(simple ? "sm.moreHint" : "sm.lessHint")} onclick={toggleSimple}>{simple ? t("sm.more") : t("sm.less")}</button>
  </div>

  <div class="content">
    {#if app.tab === "console"}<Console {server} />
    {:else if app.tab === "diag"}<Diagnostics {server} />
    {:else if app.tab === "proot"}<Proot {server} />
    {:else if app.tab === "network"}<Network {server} />
    {:else if app.tab === "players"}<Players {server} />
    {:else if app.tab === "mods"}<Mods {server} />
    {:else if app.tab === "plugins"}<Plugins {server} />
    {:else if app.tab === "backups"}<Backups {server} />
    {:else if app.tab === "reports"}<Reports {server} />
    {:else if app.tab === "schedule"}<Schedule {server} />
    {:else if app.tab === "optimize"}<Optimize {server} />
    {:else if app.tab === "launch"}<Launch {server} />
    {:else if app.tab === "properties"}<Configs {server} />
    {/if}
  </div>
</section>

<style>
  .view { display: flex; flex-direction: column; height: 100%; min-height: 0; }
  .hdr {
    display: grid;
    grid-template-columns: auto 1fr auto auto;
    align-items: center;
    gap: 18px;
    padding: 18px 22px 14px;
  }
  .core-badge { position: relative; width: 54px; height: 54px; display: grid; place-items: center; }
  .glyph {
    width: 44px;
    height: 44px;
    display: grid;
    place-items: center;
    border-radius: 50%;
    background: var(--surface-2);
    border: 1px solid var(--line);
    font: inherit;
    font-weight: 700;
    font-size: 1.05em;
    color: var(--muted);
    position: relative;
    padding: 0;
    overflow: hidden;
    cursor: pointer;
  }
  .glyph img { width: 100%; height: 100%; object-fit: cover; }
  .glyph .edit { position: absolute; inset: 0; display: grid; place-items: center; background: rgb(0 0 0 / 0.45); color: #fff; opacity: 0; transition: opacity calc(0.15s * var(--anim-k)); }
  .glyph:hover .edit, .glyph:focus-visible .edit { opacity: 1; }
  .menu-veil { position: fixed; inset: 0; z-index: 30; }
  .icon-menu { position: absolute; z-index: 31; top: calc(100% + 6px); left: 0; width: 280px; padding: 6px; display: grid; gap: 2px; background: var(--surface); border: 1px solid var(--line); border-radius: var(--radius); box-shadow: 0 14px 34px rgb(0 0 0 / 0.3); }
  .icon-menu button { display: flex; align-items: center; gap: 8px; padding: 7px 10px; border: 0; border-radius: 8px; background: none; color: var(--text); font: inherit; font-size: 0.9em; text-align: left; cursor: pointer; }
  .icon-menu button:hover { background: var(--hover); }
  .icon-menu p { margin: 4px 10px 6px; font-size: 0.8em; color: var(--muted); line-height: 1.4; }
  .ring { position: absolute; inset: 0; border-radius: 50%; border: 2px solid transparent; }
  .running .ring { border-color: var(--ok); animation: pulse calc(3.2s * var(--anim-k)) ease-out infinite; }
  .running .glyph { color: var(--ok); }
  .starting .ring, .stopping .ring { border-color: var(--warn); border-style: dashed; animation: spin calc(7s * var(--anim-k)) linear infinite; }
  .crashed .ring { border-color: var(--err); }
  .crashed .glyph { color: var(--err); }
  @keyframes pulse { 0% { box-shadow: 0 0 0 0 color-mix(in srgb, var(--ok) 45%, transparent); } 70%, 100% { box-shadow: 0 0 0 9px transparent; } }
  @keyframes spin { to { transform: rotate(360deg); } }

  .ident { min-width: 0; display: grid; gap: 4px; }
  .ident h1 { font-size: 1.35em; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .sub { font-size: 0.88em; gap: 2px 14px; min-width: 0; white-space: nowrap; flex-wrap: wrap; }
  .sub > span { flex: none; }
  .path {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    min-width: 0;
    max-width: 100%;
    padding: 0;
    border: 0;
    background: none;
    color: inherit;
    font: inherit;
    cursor: pointer;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .path:hover { color: var(--accent); }

  .stats { display: flex; gap: 18px; }
  .stats div { min-width: 3.2em; }
  .stats div { display: grid; text-align: right; }
  .stats span { font-size: 0.78em; color: var(--muted); }
  .stats b { font-weight: 600; font-variant-numeric: tabular-nums; }
  .tps-ok { color: var(--ok); }
  .tps-mid { color: var(--warn); }
  .tps-bad { color: var(--err); }
  .actions { display: flex; gap: 8px; }

  .progress { position: relative; margin: 0 22px 8px; height: 24px; border-radius: 6px; background: var(--surface-2); overflow: hidden; }
  .progress .bar { position: absolute; inset: 0 auto 0 0; background: var(--accent-soft); transition: width 0.25s; }
  .progress span { position: relative; display: block; padding: 3px 10px; font-size: 0.82em; color: var(--muted); }

  .tabsbar { display: flex; align-items: center; border-bottom: 1px solid var(--line); }
  .tabs { flex: 1; min-width: 0; display: flex; gap: 2px; padding: 0 16px; overflow-x: auto; scrollbar-width: none; mask-image: linear-gradient(to right, #000 calc(100% - 28px), transparent); }
  .tabs::-webkit-scrollbar { display: none; }
  .tabs button { flex: none; }
  .tabs button {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    padding: 10px 12px;
    border: 0;
    border-bottom: 2px solid transparent;
    margin-bottom: -1px;
    background: none;
    color: var(--muted);
    font: inherit;
    cursor: pointer;
  }
  .tabs button:hover { color: var(--text); }
  .mode { flex: none; margin: 0 12px 0 4px; padding: 4px 10px; border: 1px solid var(--line); border-radius: 999px; background: none; color: var(--muted); font: inherit; font-size: 0.8em; cursor: pointer; white-space: nowrap; }
  .mode:hover { color: var(--text); border-color: var(--accent); }
  .tabs button.active { color: var(--text); border-bottom-color: var(--accent); }
  .content { flex: 1; min-height: 0; display: flex; flex-direction: column; }

  @media (max-width: 1180px) {
    .hdr { grid-template-columns: auto 1fr auto; }
    .stats { grid-column: 1 / -1; order: 4; justify-content: flex-start; }
    .stats div { text-align: left; }
  }
</style>

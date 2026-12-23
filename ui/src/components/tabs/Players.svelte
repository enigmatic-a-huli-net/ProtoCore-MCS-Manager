<script lang="ts">
  import { onDestroy } from "svelte";
  import { ask } from "@tauri-apps/plugin-dialog";
  import Icon from "../Icon.svelte";
  import PlayerCard from "./PlayerCard.svelte";
  import { api, type PlayerButton, type PlayerRow, type PlayersInfo, type ServerEntry } from "../../lib/api";
  import { app, status, t, toast, fail } from "../../lib/store.svelte";
  import type { Key } from "../../lib/i18n";

  let { server }: { server: ServerEntry } = $props();

  let info = $state<PlayersInfo | null>(null);
  let q = $state("");
  let open = $state("");
  let reason = $state("");
  let addName = $state("");
  let side = $state<"chat" | "audit">("chat");
  let sel = $state<Record<string, boolean>>({});
  let bulkAction = $state("whitelist_add");
  let bulkArg = $state("");
  let bulkMinutes = $state(60);
  let editButtons = $state(false);
  let buttons = $state<PlayerButton[]>([]);

  async function load() {
    try {
      info = await api.playersInfo(server.id);
    } catch (e) {
      fail(e);
    }
  }
  load();
  const timer = setInterval(() => !document.hidden && load(), 5000);
  onDestroy(() => clearInterval(timer));
  // сразу обновить, когда кто-то зашёл или вышел
  $effect(() => {
    status(server.id).players.length;
    load();
  });

  const running = $derived(info?.running ?? false);
  const shown = $derived((info?.rows ?? []).filter((r) => !q || r.name.toLowerCase().includes(q.toLowerCase())));
  const onlineN = $derived(info?.rows.filter((r) => r.online).length ?? 0);
  const selected = $derived(Object.keys(sel).filter((k) => sel[k]));
  const allSel = $derived(shown.length > 0 && shown.every((r) => sel[r.name]));
  function toggleAll() {
    const on = !allSel;
    for (const r of shown) sel[r.name] = on;
  }

  const BULK = [
    ["whitelist_add", "pl2.wlAdd"], ["whitelist_remove", "pl2.wlRemove"], ["op", "pl2.op"], ["deop", "pl2.deop"],
    ["gm_survival", "pc.gm0"], ["gm_creative", "pc.gm1"], ["gm_adventure", "pc.gm2"], ["gm_spectator", "pc.gm3"],
    ["heal", "pc.heal"], ["feed", "pc.feed"], ["give", "pc.give"], ["tell", "pc.msg"],
    ["kick", "pl2.kick"], ["tempban", "pc.tempbanBtn"], ["ban", "pc.banForever"], ["pardon", "pl2.pardon"],
  ] as const;
  const bulkNeedsArg = $derived(["give", "tell", "kick", "tempban", "ban"].includes(bulkAction));
  async function runBulk() {
    const names = selected;
    if (!names.length) return;
    if (["ban", "tempban", "kick"].includes(bulkAction) && !(await ask(t("pc.confirmBulk", { n: names.length }), { kind: "warning" }))) return;
    try {
      const r = await api.playersBulk(server.id, bulkAction, names, bulkArg, bulkMinutes);
      if (r.errors.length) fail(r.errors.join("\n"));
      toast(t("pc.bulkDone", { n: r.ok }), "ok");
      setTimeout(load, 800);
    } catch (e) {
      fail(e);
    }
  }

  function openButtons() {
    buttons = $state.snapshot(server.player_buttons ?? []) as PlayerButton[];
    editButtons = !editButtons;
  }
  async function saveButtons() {
    try {
      const clean = buttons.filter((b) => b.label.trim() && b.command.trim()).map((b) => ({ ...b, command: b.command.trim().replace(/^\//, "") }));
      const upd = await api.updateServer({ ...$state.snapshot(server), player_buttons: clean } as ServerEntry);
      server.player_buttons = upd.player_buttons;
      editButtons = false;
      toast(t("set.saved"), "ok");
    } catch (e) {
      fail(e);
    }
  }

  // ---- статистика: максимум онлайна по часам за 7 дней
  const hoursChart = $derived.by(() => {
    const now = Math.floor(Date.now() / 1000 / 3600);
    const bins = new Array(168).fill(0);
    for (const [ts, n] of info?.samples ?? []) {
      const h = now - Math.floor(ts / 3600);
      if (h >= 0 && h < 168) bins[167 - h] = Math.max(bins[167 - h], n);
    }
    return bins;
  });
  const peak = $derived(Math.max(1, ...hoursChart));
  const top = $derived([...(info?.rows ?? [])].sort((a, b) => b.total_secs - a.total_secs).filter((r) => r.total_secs > 0).slice(0, 5));
  async function allow(name: string) {
    await act("whitelist_add", name);
  }
  async function dropReq(name: string) {
    await api.playerRequestDrop(server.id, name);
    load();
  }

  async function act(action: string, name: string, needReason = false) {
    if (action === "ban" && !(await ask(t("pl2.confirmBan", { name }), { kind: "warning" }))) return;
    try {
      await api.playerAction(server.id, action, name, needReason ? reason : "");
      reason = "";
      setTimeout(load, 700);
    } catch (e) {
      fail(e);
    }
  }

  async function addPlayer() {
    const n = addName.trim();
    if (!n) return;
    await act("whitelist_add", n);
    addName = "";
  }

  const ago = (sec: number) => {
    if (!sec) return "—";
    const d = Date.now() / 1000 - sec;
    const ru = app.config?.language !== "en";
    if (d < 3600) return ru ? `${Math.max(1, Math.round(d / 60))} мин назад` : `${Math.max(1, Math.round(d / 60))} min ago`;
    if (d < 86400) return ru ? `${Math.round(d / 3600)} ч назад` : `${Math.round(d / 3600)} h ago`;
    return new Date(sec * 1000).toLocaleDateString();
  };
  const hours = (r: PlayerRow) => {
    const s = r.total_secs + (r.online_since ? Date.now() / 1000 - r.online_since : 0);
    return s >= 3600 ? `${(s / 3600).toFixed(1)} ч` : `${Math.round(s / 60)} мин`;
  };
  const time = (sec: number) => new Date(sec * 1000).toLocaleString([], { hour: "2-digit", minute: "2-digit", day: "2-digit", month: "2-digit" });
  const head = "https://mc-heads.net/avatar/";
  async function toggleHash(e: Event) {
    const on = (e.currentTarget as HTMLInputElement).checked;
    try {
      await api.setHashIps(on);
      if (app.config) app.config.hash_player_ips = on;
      setTimeout(load, 300);
    } catch (err) {
      fail(err);
    }
  }
</script>

<div class="layout">
  <div class="main scroll">
    <div class="bar">
      <div class="search">
        <Icon name="search" size={14} />
        <input placeholder={t("mods.search")} bind:value={q} />
      </div>
      <span class="chip {onlineN ? 'ok' : ''}">{t("pl2.online", { n: onlineN })}</span>
      <span class="grow"></span>
      <button class="btn sm" class:primary={editButtons} onclick={openButtons}><Icon name="sliders" size={13} />{t("pc.buttons")}</button>
      {#if info}
        <span class="muted small">{t("pl2.whitelist")}: <b>{info.lists.whitelist_on ? t("pl2.wlOn") : t("pl2.wlOff")}</b></span>
        <button class="btn sm" disabled={!running} onclick={() => act(info!.lists.whitelist_on ? "whitelist_off" : "whitelist_on", "")}>
          {info.lists.whitelist_on ? t("pl2.turnOff") : t("pl2.turnOn")}
        </button>
      {/if}
    </div>
    {#if !running}<p class="muted small note">{t("pl2.notRunning")}</p>{/if}

    <form class="add" onsubmit={(e) => { e.preventDefault(); addPlayer(); }}>
      <input placeholder={t("pl2.add")} bind:value={addName} disabled={!running} maxlength="17" />
      <button class="btn sm" type="submit" disabled={!running || !addName.trim()}><Icon name="plus" size={13} />{t("pl2.wlAdd")}</button>
    </form>

    {#if editButtons}
      <section class="panel btns">
        <p class="muted small" style="margin:0">{t("pc.buttonsHint")}</p>
        {#each buttons as b, i}
          <div class="row">
            <input class="lbl" bind:value={b.label} placeholder={t("pc.btnLabel")} maxlength="30" />
            <input class="grow mono" bind:value={b.command} placeholder="give {'{player}'} minecraft:bread 16" />
            <label class="check small"><input type="checkbox" bind:checked={b.confirm} />{t("pc.btnConfirm")}</label>
            <button class="btn sm ghost" onclick={() => buttons.splice(i, 1)}><Icon name="x" size={13} /></button>
          </div>
        {/each}
        <div class="row">
          <button class="btn sm" onclick={() => buttons.push({ label: "", command: "", confirm: false })}><Icon name="plus" size={13} />{t("pc.btnAdd")}</button>
          <span class="grow"></span>
          <button class="btn sm primary" onclick={saveButtons}>{t("pc.btnSave")}</button>
        </div>
      </section>
    {/if}

    {#if info?.requests.length}
      <section class="panel reqs">
        <h3><Icon name="user" size={14} />{t("pc.requests")}</h3>
        {#each info.requests as r}
          <div class="row">
            <img src={`${head}${encodeURIComponent(r.name)}/20`} alt="" width="20" height="20" />
            <b>{r.name}</b>
            <span class="muted small">{ago(r.ts)}{r.tries > 1 ? ` · ${t("pc.tries", { n: r.tries })}` : ""}</span>
            <span class="grow"></span>
            <button class="btn sm primary" disabled={!running} onclick={() => allow(r.name)}>{t("pc.allow")}</button>
            <button class="btn sm ghost" onclick={() => dropReq(r.name)}><Icon name="x" size={13} /></button>
          </div>
        {/each}
      </section>
    {/if}

    {#if selected.length}
      <div class="bulk panel">
        <b>{t("pc.selected", { n: selected.length })}</b>
        <select bind:value={bulkAction}>
          {#each BULK as [a, k]}<option value={a}>{t(k)}</option>{/each}
          {#each server.player_buttons ?? [] as b, i}<option value={`custom:${i}`}>★ {b.label}</option>{/each}
        </select>
        {#if bulkNeedsArg}
          <input class="grow" bind:value={bulkArg} placeholder={bulkAction === "give" ? "minecraft:diamond 5" : bulkAction === "tell" ? t("pc.msgPh") : t("pl2.reason")} />
        {/if}
        {#if bulkAction === "tempban"}
          <select bind:value={bulkMinutes}>
            <option value={60}>{t("pc.h1")}</option><option value={1440}>{t("pc.d1")}</option><option value={10080}>{t("pc.d7")}</option>
          </select>
        {/if}
        <button class="btn sm primary" disabled={!running} onclick={runBulk}>{t("pc.apply")}</button>
        <button class="btn sm ghost" onclick={() => (sel = {})}>{t("pc.unselect")}</button>
      </div>
    {/if}

    {#if info && !info.rows.length}<div class="empty">{t("pl2.empty")}</div>{/if}
    {#if shown.length}
      <label class="check small selall"><input type="checkbox" checked={allSel} onchange={toggleAll} />{t("pc.selectAll")}</label>
    {/if}

    <div class="list">
      {#each shown as r (r.name)}
        <div class="item" class:expanded={open === r.name}>
          <div class="rowwrap">
          <input type="checkbox" class="sel" bind:checked={sel[r.name]} />
          <button class="row1" onclick={() => (open = open === r.name ? "" : r.name)}>
            <img src={`${head}${encodeURIComponent(r.name)}/32`} alt="" width="32" height="32" loading="lazy" onerror={(e) => ((e.currentTarget as HTMLImageElement).style.visibility = "hidden")} />
            <span class="dot" class:on={r.online}></span>
            <span class="name">{r.name}</span>
            {#if r.op}<span class="chip accent">OP</span>{/if}
            {#if r.whitelisted}<span class="chip">WL</span>{/if}
            {#if r.banned}<span class="chip err">ban</span>{/if}
            <span class="grow"></span>
            <span class="muted small">{r.online ? t("pl2.now") : t("pl2.seen", { t: ago(r.last_seen) })}</span>
            <span class="muted small w">{t("pl2.time", { h: hours(r) })}</span>
          </button>
          </div>
          {#if open === r.name}
            <PlayerCard {server} row={r} {running} others={(info?.rows ?? []).filter((x) => x.online && x.name !== r.name).map((x) => x.name)} onChanged={load} />
          {/if}
        </div>
      {/each}
    </div>

    {#if info?.shared_ips.length}
      <section class="panel alts">
        <h3><Icon name="alert" size={14} />{t("pl2.alts")}</h3>
        {#each info.shared_ips as [ip, names]}
          <div class="small"><span class="mono muted">{ip}</span> — {names.join(", ")}</div>
        {/each}
      </section>
    {/if}
    {#if info?.samples.length}
      <section class="panel stats">
        <h3>{t("pc.stats")}</h3>
        <div class="chart" title={t("pc.chartHint")}>
          {#each hoursChart as n, i}
            <div class="hb" style={`height:${Math.round((n / peak) * 100)}%`} title={`${n}`} class:day={i % 24 === 0}></div>
          {/each}
        </div>
        <div class="muted small row"><span>{t("pc.week")}</span><span class="grow"></span><span>{t("pc.peak", { n: peak })}</span></div>
        {#if top.length}
          <div class="top">
            {#each top as r, i}
              <span class="small">{i + 1}. <b>{r.name}</b> <span class="muted">{hours(r)}</span></span>
            {/each}
          </div>
        {/if}
      </section>
    {/if}
    <label class="check small privacy"><input type="checkbox" checked={!!app.config?.hash_player_ips} onchange={toggleHash} />{t("pl2.hashIps")}</label>
  </div>

  <aside class="side">
    <div class="seg">
      <button class:on={side === "chat"} onclick={() => (side = "chat")}>{t("pl2.chat")}</button>
      <button class:on={side === "audit"} onclick={() => (side = "audit")}>{t("pl2.audit")}</button>
    </div>
    <div class="feed scroll">
      {#if side === "chat"}
        {#each info?.chat ?? [] as c}
          <div class="msg"><span class="muted ts">{time(c.ts)}</span><b>{c.name}</b> {c.msg}</div>
        {:else}
          <p class="muted small">{t("pl2.chatEmpty")}</p>
        {/each}
      {:else}
        {#each info?.audit ?? [] as a}
          <div class="msg"><span class="muted ts">{time(a.ts)}</span><span class="chip">{t(`pl2.by.${a.by}` as Key) === `pl2.by.${a.by}` ? a.by : t(`pl2.by.${a.by}` as Key)}</span> <span class="mono">{a.cmd}</span></div>
        {:else}
          <p class="muted small">{t("pl2.auditEmpty")}</p>
        {/each}
      {/if}
    </div>
  </aside>
</div>

<style>
  .layout { flex: 1; min-height: 0; display: grid; grid-template-columns: 1fr 340px; }
  .main { padding: 12px 16px 18px; display: grid; align-content: start; gap: 10px; }
  .bar { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
  .search { position: relative; width: 220px; color: var(--muted); }
  .search :global(svg) { position: absolute; left: 10px; top: 50%; transform: translateY(-50%); }
  .search input { padding-left: 30px; height: 2.1em; }
  .small { font-size: 0.86em; }
  .note { margin: 0; }
  .add { display: flex; gap: 8px; max-width: 460px; }
  .add input { height: 2.1em; }
  .list { display: grid; gap: 2px; }
  .item { border-radius: var(--radius); border: 1px solid transparent; }
  .item:hover, .item.expanded { background: var(--surface); border-color: var(--line); }
  .row1 { display: flex; align-items: center; gap: 10px; width: 100%; padding: 6px 12px; border: 0; background: none; color: inherit; font: inherit; text-align: left; cursor: pointer; }
  .row1 img { border-radius: 4px; image-rendering: pixelated; background: var(--surface-2); }
  .dot { width: 8px; height: 8px; border-radius: 50%; background: var(--line); flex: none; }
  .dot.on { background: var(--ok); }
  .name { font-weight: 550; }
  .w { min-width: 7.5em; text-align: right; }
  .rowwrap { display: flex; align-items: center; }
  .sel { margin-left: 10px; }
  .selall { color: var(--muted); padding-left: 10px; }
  .bulk { display: flex; flex-wrap: wrap; gap: 8px; align-items: center; padding: 8px 12px; position: sticky; top: 0; z-index: 2; }
  .bulk select, .bulk input { height: 2em; width: auto; }
  .bulk input.grow { flex: 1; min-width: 12em; }
  .btns, .reqs, .stats { padding: 10px 14px; display: grid; gap: 8px; }
  .btns .lbl { width: 11em; }
  .btns input { height: 2em; }
  .btns .lbl { flex: none; }
  .reqs h3, .stats h3 { display: flex; align-items: center; gap: 6px; font-size: 0.92em; margin: 0; }
  .reqs img { border-radius: 3px; image-rendering: pixelated; }
  .chart { display: flex; align-items: flex-end; gap: 1px; height: 70px; padding: 4px 0; border-bottom: 1px solid var(--line); }
  .hb { flex: 1; min-height: 1px; background: var(--accent); opacity: 0.75; border-radius: 1px 1px 0 0; }
  .hb.day { box-shadow: -1px 0 0 var(--line); }
  .top { display: flex; flex-wrap: wrap; gap: 6px 16px; }
  .privacy { color: var(--muted); }
  .alts { padding: 10px 14px; display: grid; gap: 4px; }
  .alts h3 { display: flex; align-items: center; gap: 6px; font-size: 0.92em; color: var(--warn); }
  .side { display: flex; flex-direction: column; min-height: 0; border-left: 1px solid var(--line); padding: 12px; gap: 8px; }
  .seg { display: flex; padding: 3px; background: var(--surface-2); border-radius: calc(var(--radius) * 0.8); }
  .seg button { flex: 1; padding: 4px 10px; border: 0; border-radius: calc(var(--radius) * 0.6); background: none; color: var(--muted); font: inherit; font-size: 0.9em; cursor: pointer; }
  .seg button.on { background: var(--surface); color: var(--text); box-shadow: 0 1px 2px rgb(0 0 0 / 0.15); }
  .feed { flex: 1; display: grid; align-content: start; gap: 4px; font-size: 0.88em; }
  .msg { overflow-wrap: anywhere; user-select: text; }
  .ts { font-size: 0.85em; margin-right: 6px; font-variant-numeric: tabular-nums; }
  @media (max-width: 1100px) { .layout { grid-template-columns: 1fr; } .side { display: none; } }
</style>

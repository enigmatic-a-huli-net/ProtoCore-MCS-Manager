<script lang="ts">
  import { ask } from "@tauri-apps/plugin-dialog";
  import Icon from "../Icon.svelte";
  import { api, type PlayerCardInfo, type PlayerRow, type ServerEntry } from "../../lib/api";
  import { app, t, toast, fail } from "../../lib/store.svelte";

  let { server, row, running, others, onChanged }: { server: ServerEntry; row: PlayerRow; running: boolean; others: string[]; onChanged: () => void } = $props();

  let card = $state<PlayerCardInfo | null>(null);
  let note = $state("");
  let reason = $state("");
  let banFor = $state(60);
  let item = $state("minecraft:diamond");
  let count = $state(1);
  let tpTo = $state("");
  let coords = $state("");
  let msg = $state("");
  let xp = $state(5);
  let sect = $state<"info" | "inv" | "chat" | "reports">("info");

  async function load() {
    try {
      card = await api.playerCard(server.id, row.name);
      note = card.note;
    } catch (e) {
      fail(e);
    }
  }
  load();

  async function act(action: string, arg = "", opts: { confirm?: string; minutes?: number } = {}) {
    if (opts.confirm && !(await ask(opts.confirm, { kind: "warning" }))) return;
    try {
      await api.playerAction(server.id, action, row.name, arg, opts.minutes);
      toast(t("pc.sent"), "ok");
      setTimeout(() => {
        onChanged();
        load();
      }, 800);
    } catch (e) {
      fail(e);
    }
  }

  async function custom(i: number) {
    const b = server.player_buttons[i];
    if (b.confirm && !(await ask(t("pc.confirmCustom", { label: b.label, name: row.name }), { kind: "warning" }))) return;
    try {
      const r = await api.playersBulk(server.id, `custom:${i}`, [row.name]);
      if (r.errors.length) fail(r.errors.join("\n"));
      else toast(t("pc.sent"), "ok");
    } catch (e) {
      fail(e);
    }
  }

  async function saveNote() {
    if (!card || note === card.note) return;
    try {
      await api.playerNote(server.id, row.name, note);
      card.note = note;
      toast(t("pc.noteSaved"), "ok");
    } catch (e) {
      fail(e);
    }
  }

  const BAN_TIMES = [
    [30, "pc.m30"],
    [60, "pc.h1"],
    [360, "pc.h6"],
    [1440, "pc.d1"],
    [10080, "pc.d7"],
    [43200, "pc.d30"],
  ] as const;

  const date = (sec: number) => (sec ? new Date(sec * 1000).toLocaleString([], { day: "2-digit", month: "2-digit", year: "numeric", hour: "2-digit", minute: "2-digit" }) : "—");
  const gm = (n: number | null) => (n === null ? "—" : [t("pc.gm0"), t("pc.gm1"), t("pc.gm2"), t("pc.gm3")][n] ?? String(n));
  const short = (id: string) => id.replace(/^minecraft:/, "").replace(/_/g, " ");
  const dim = (d: string) => ({ "minecraft:overworld": t("pc.over"), "minecraft:the_nether": t("pc.nether"), "minecraft:the_end": t("pc.end") })[d] ?? d;

  // слоты: 0–8 хотбар, 9–35 рюкзак, 100–103 броня, -106 вторая рука
  const slot = (n: number) => card?.live?.inventory.find((i) => i.slot === n);
  const ARMOR = [103, 102, 101, 100];
</script>

<div class="card">
  <div class="tabs">
    <button class:on={sect === "info"} onclick={() => (sect = "info")}>{t("pc.info")}</button>
    <button class:on={sect === "inv"} disabled={!card?.live} onclick={() => (sect = "inv")}>{t("pc.inv")}</button>
    <button class:on={sect === "chat"} onclick={() => (sect = "chat")}>{t("pc.chat")} {card?.chat.length ? `(${card.chat.length})` : ""}</button>
    <button class:on={sect === "reports"} onclick={() => (sect = "reports")}>{t("pc.reports")} {card?.reports.length ? `(${card.reports.length})` : ""}</button>
    <span class="grow"></span>
    <button class="btn sm ghost" onclick={load} title={t("pc.refresh")}><Icon name="restart" size={13} /></button>
  </div>

  {#if sect === "info"}
    <div class="facts">
      <div><span class="muted">{t("pc.first")}</span>{date(card?.rec.first_seen ?? row.first_seen)}</div>
      <div><span class="muted">{t("pc.last")}</span>{row.online ? t("pl2.now") : date(row.last_seen)}</div>
      <div><span class="muted">{t("pc.sessions")}</span>{row.sessions}</div>
      {#if card?.uuid}<div><span class="muted">UUID</span><span class="mono small">{card.uuid}</span></div>{/if}
      {#if row.ips.length}<div><span class="muted">IP</span><span class="mono small">{row.ips.join(", ")}</span></div>{/if}
      {#if card?.alts.length}<div><span class="muted">{t("pc.alts")}</span><span class="warn">{card.alts.join(", ")}</span></div>{/if}
      {#if card?.tempban}<div><span class="muted">{t("pc.tempban")}</span><span class="err">{t("pc.until", { t: date(card.tempban.until) })}{card.tempban.reason ? ` · ${card.tempban.reason}` : ""}</span></div>{/if}
    </div>
    {#if card?.live}
      {@const l = card.live}
      <div class="live">
        <span title={t("pc.health")}>❤ {l.health?.toFixed(1) ?? "—"}</span>
        <span title={t("pc.food")}>🍗 {l.food ?? "—"}</span>
        <span title={t("pc.xp")}>✦ {l.xp_level ?? "—"}</span>
        <span>{gm(l.gamemode)}</span>
        <span>{dim(l.dimension)}</span>
        {#if l.pos}<span class="mono">{l.pos.map((x) => Math.round(x)).join(" ")}</span>{/if}
      </div>
    {/if}
  {:else if sect === "inv" && card?.live}
    <div class="inv">
      <div class="armor">
        {#each ARMOR as n}
          {@const it = slot(n)}
          <div class="cell" title={it ? `${it.id} ×${it.count}` : ""}>{#if it}<span>{short(it.id)}</span>{#if it.count > 1}<b>{it.count}</b>{/if}{/if}</div>
        {/each}
        {#if slot(-106)}<div class="cell off" title={slot(-106)!.id}><span>{short(slot(-106)!.id)}</span></div>{/if}
      </div>
      <div class="grid9">
        {#each Array.from({ length: 27 }, (_, i) => i + 9) as n}
          {@const it = slot(n)}
          <div class="cell" title={it ? `${it.id} ×${it.count}` : ""}>{#if it}<span>{short(it.id)}</span>{#if it.count > 1}<b>{it.count}</b>{/if}{/if}</div>
        {/each}
      </div>
      <div class="grid9 hot">
        {#each Array.from({ length: 9 }, (_, i) => i) as n}
          {@const it = slot(n)}
          <div class="cell" title={it ? `${it.id} ×${it.count}` : ""}>{#if it}<span>{short(it.id)}</span>{#if it.count > 1}<b>{it.count}</b>{/if}{/if}</div>
        {/each}
      </div>
    </div>
  {:else if sect === "chat"}
    <div class="feed">
      {#each card?.chat ?? [] as c}
        <div class="small"><span class="muted">{date(c.ts)}</span> {c.msg}</div>
      {:else}
        <p class="muted small">{t("pl2.chatEmpty")}</p>
      {/each}
      {#if card?.audit.length}
        <p class="muted small sub">{t("pc.commands")}</p>
        {#each card.audit as a}
          <div class="small"><span class="muted">{date(a.ts)}</span> <span class="mono">{a.cmd}</span></div>
        {/each}
      {/if}
    </div>
  {:else if sect === "reports"}
    <div class="feed">
      {#each card?.reports ?? [] as r}
        <div class="small"><span class="chip">{r.type}</span> <span class="muted">{r.time.slice(0, 16).replace("T", " ")}</span> {r.text}</div>
      {:else}
        <p class="muted small">{t("pc.noReports")}</p>
      {/each}
    </div>
  {/if}

  <label class="field note"><span>{t("pc.note")}</span><textarea rows="2" bind:value={note} onblur={saveNote} placeholder={t("pc.notePh")}></textarea></label>

  {#if !running}
    <p class="muted small">{t("pl2.notRunning")}</p>
  {:else}
    <div class="groups">
      <div class="grp">
        <span class="gl">{t("pc.rights")}</span>
        {#if row.op}<button class="btn sm" onclick={() => act("deop")}>{t("pl2.deop")}</button>{:else}<button class="btn sm" onclick={() => act("op", "", { confirm: t("pc.confirmOp", { name: row.name }) })}>{t("pl2.op")}</button>{/if}
        {#if row.whitelisted}<button class="btn sm" onclick={() => act("whitelist_remove")}>{t("pl2.wlRemove")}</button>{:else}<button class="btn sm" onclick={() => act("whitelist_add")}>{t("pl2.wlAdd")}</button>{/if}
      </div>
      {#if row.online}
        <div class="grp">
          <span class="gl">{t("pc.mode")}</span>
          {#each ["survival", "creative", "adventure", "spectator"] as m, i}
            <button class="btn sm" class:primary={card?.live?.gamemode === i} onclick={() => act(`gm_${m}`)}>{gm(i)}</button>
          {/each}
        </div>
        <div class="grp">
          <span class="gl">{t("pc.state")}</span>
          <button class="btn sm" onclick={() => act("heal")}>❤ {t("pc.heal")}</button>
          <button class="btn sm" onclick={() => act("feed")}>🍗 {t("pc.feed")}</button>
          <button class="btn sm" onclick={() => act("clear_effects")}>{t("pc.clearFx")}</button>
          <input class="num" type="number" bind:value={xp} min="-1000" max="1000" />
          <button class="btn sm" onclick={() => act("xp", String(xp))}>{t("pc.addXp")}</button>
          <button class="btn sm danger" onclick={() => act("kill", "", { confirm: t("pc.confirmKill", { name: row.name }) })}>{t("pc.kill")}</button>
        </div>
        <div class="grp">
          <span class="gl">{t("pc.tp")}</span>
          <select bind:value={tpTo}>
            <option value="">{t("pc.toPlayer")}</option>
            {#each others as o}<option value={o}>{o}</option>{/each}
          </select>
          <button class="btn sm" disabled={!tpTo} onclick={() => act("tp_to", tpTo)}>{t("pc.go")}</button>
          <input class="coords" bind:value={coords} placeholder="x y z" />
          <button class="btn sm" disabled={!coords.trim()} onclick={() => act("tp_pos", coords)}>{t("pc.go")}</button>
        </div>
        <div class="grp">
          <span class="gl">{t("pc.items")}</span>
          <input class="item" bind:value={item} placeholder="minecraft:diamond" />
          <input class="num" type="number" bind:value={count} min="1" max="6400" />
          <button class="btn sm" disabled={!item.trim()} onclick={() => act("give", `${item} ${count}`)}>{t("pc.give")}</button>
          <button class="btn sm danger" onclick={() => act("clear_inventory", "", { confirm: t("pc.confirmClear", { name: row.name }) })}>{t("pc.clearInv")}</button>
        </div>
        <div class="grp">
          <span class="gl">{t("pc.msg")}</span>
          <input class="grow" bind:value={msg} maxlength="200" placeholder={t("pc.msgPh")} onkeydown={(e) => e.key === "Enter" && msg.trim() && (act("tell", msg), (msg = ""))} />
          <button class="btn sm" disabled={!msg.trim()} onclick={() => { act("tell", msg); msg = ""; }}>{t("pc.send")}</button>
        </div>
      {/if}
      {#if server.player_buttons.length}
        <div class="grp">
          <span class="gl">{t("pc.custom")}</span>
          {#each server.player_buttons as b, i}
            <button class="btn sm" title={b.command} onclick={() => custom(i)}>{b.label}</button>
          {/each}
        </div>
      {/if}
      <div class="grp punish">
        <span class="gl">{t("pc.punish")}</span>
        {#if row.banned}
          <button class="btn sm" onclick={() => act("pardon")}>{t("pl2.pardon")}</button>
        {:else}
          <input class="grow" bind:value={reason} maxlength="120" placeholder={t("pl2.reason")} />
          <button class="btn sm" disabled={!row.online} onclick={() => act("kick", reason)}>{t("pl2.kick")}</button>
          <select bind:value={banFor}>
            {#each BAN_TIMES as [m, k]}<option value={m}>{t(k)}</option>{/each}
          </select>
          <button class="btn sm danger" onclick={() => act("tempban", reason, { minutes: banFor, confirm: t("pc.confirmTempban", { name: row.name }) })}>{t("pc.tempbanBtn")}</button>
          <button class="btn sm danger" onclick={() => act("ban", reason, { confirm: t("pl2.confirmBan", { name: row.name }) })}>{t("pc.banForever")}</button>
        {/if}
      </div>
    </div>
  {/if}
</div>

<style>
  .card { display: grid; gap: 10px; padding: 4px 12px 14px 40px; min-width: 0; }
  .tabs { display: flex; gap: 4px; align-items: center; border-bottom: 1px solid var(--line); }
  .tabs button:not(.btn) { border: 0; background: none; color: var(--muted); font: inherit; font-size: 0.88em; padding: 6px 10px; cursor: pointer; border-bottom: 2px solid transparent; margin-bottom: -1px; }
  .tabs button.on { color: var(--text); border-bottom-color: var(--accent); }
  .tabs button:disabled { opacity: 0.4; cursor: default; }
  .facts { display: grid; grid-template-columns: repeat(auto-fill, minmax(230px, 1fr)); gap: 4px 16px; font-size: 0.9em; }
  .facts > div { display: flex; gap: 8px; align-items: baseline; }
  .facts .muted { min-width: 7.5em; }
  .warn { color: var(--warn); }
  .err { color: var(--err); }
  .live { display: flex; flex-wrap: wrap; gap: 14px; padding: 8px 12px; background: var(--surface-2); border-radius: var(--radius); font-size: 0.9em; }
  .inv { display: grid; gap: 8px; justify-content: start; min-width: 0; }
  .armor { display: flex; gap: 4px; }
  .grid9 { display: grid; grid-template-columns: repeat(9, minmax(0, 58px)); gap: 3px; }
  .grid9.hot { margin-top: 4px; }
  .cell { width: 58px; max-width: 100%; box-sizing: border-box; height: 42px; border: 1px solid var(--line); border-radius: 6px; background: var(--console); font-size: 10px; line-height: 1.1; padding: 3px; position: relative; overflow: hidden; color: var(--muted); }
  .cell span { display: block; overflow: hidden; text-overflow: ellipsis; word-break: break-word; max-height: 2.3em; color: var(--text); }
  .cell b { position: absolute; right: 4px; bottom: 2px; font-size: 11px; }
  .cell.off { border-style: dashed; }
  .feed { display: grid; gap: 4px; max-height: 220px; overflow-y: auto; }
  .sub { margin: 6px 0 0; }
  .note textarea { resize: vertical; min-height: 2.4em; padding: 6px 10px; border-radius: calc(var(--radius) * 0.7); border: 1px solid var(--line); background: var(--surface-2); color: var(--text); font: inherit; font-size: 0.9em; }
  .groups { display: grid; gap: 6px; }
  .grp { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; }
  .gl { min-width: 7.5em; font-size: 0.82em; color: var(--muted); }
  .grp input, .grp select { height: 2em; width: auto; flex: none; }
  .grp input.grow { flex: 1; min-width: 12em; }
  .num { width: 5.5em; }
  .coords { width: 9em; }
  .item { width: 14em; }
  .small { font-size: 0.86em; }
</style>

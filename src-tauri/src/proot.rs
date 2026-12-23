//! Proot: связка ИИ-помощника (pcm_core::ai) с менеджером — инструменты, диалоги, команды.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pcm_core::ai::{self, AiSettings, Host, Session, ToolCall};
use pcm_core::config::ServerEntry;
use pcm_core::process::{Level, Status};
use pcm_core::{cfgfiles, mods, plugins, props, Error};
use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager};

use crate::commands::{bg, journal, R};
use crate::state::AppState;

#[derive(Default)]
pub struct Proot {
    sessions: Mutex<HashMap<String, Session>>,
    busy: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

#[derive(Serialize, Clone)]
pub struct ProotView {
    view: Vec<ai::ViewItem>,
    pending: Option<ai::Pending>,
    busy: bool,
    /// Почему Proot сейчас недоступен (пусто — всё готово)
    unavailable: String,
    no_tools: bool,
    name: String,
}

#[derive(Serialize, Clone)]
struct Progress {
    id: String,
    text: String,
}

fn en(app: &AppHandle) -> bool {
    app.state::<AppState>().config.lock().unwrap().language == "en"
}

fn server(app: &AppHandle, id: &str) -> Result<ServerEntry, String> {
    app.state::<AppState>().config.lock().unwrap().server(id).cloned().ok_or_else(|| "сервер не найден".to_string())
}

// ===================================================================== инструменты

struct H<'a> {
    app: &'a AppHandle,
    id: String,
    stop: Arc<AtomicBool>,
    /// Для Telegram: только чтение
    read_only: bool,
}

fn s_arg(c: &ToolCall, k: &str) -> String {
    c.args.get(k).map(|v| match v {
        Value::String(s) => s.trim().to_string(),
        Value::Null => String::new(),
        other => other.to_string(),
    })
    .unwrap_or_default()
}

fn problem_line(text: &str, level: Level) -> bool {
    matches!(level, Level::Warn | Level::Error) || text.trim_start().starts_with("at ") || text.contains("Exception")
}

fn connection_line(text: &str) -> bool {
    let l = text.to_lowercase();
    [
        "joined the game", "left the game", "lost connection", "disconnecting", "logged in with entity",
        "uuid of player", "failed to verify", "not white-listed", "not whitelisted", "banned", "kicked", "outdated",
        "authentication servers", "invalid session", "mismatched mod", "modded", "connection refused",
    ]
    .iter()
    .any(|k| l.contains(k))
}

impl H<'_> {
    fn state(&self) -> tauri::State<'_, AppState> {
        self.app.state::<AppState>()
    }

    fn srv(&self) -> pcm_core::Result<ServerEntry> {
        server(self.app, &self.id).map_err(Error::other)
    }

    /// Консоль менеджера; если сервер в этот раз не запускали — хвост logs/latest.log.
    fn console(&self) -> Vec<pcm_core::process::LogLine> {
        let buf = self.state().pm.log_buffer(&self.id, 0);
        if buf.iter().any(|l| l.level != Level::System) {
            return buf;
        }
        let Ok(s) = self.srv() else { return buf };
        let text = std::fs::read_to_string(s.dir().join("logs/latest.log")).unwrap_or_default();
        let lines: Vec<&str> = text.lines().collect();
        lines[lines.len().saturating_sub(600)..]
            .iter()
            .enumerate()
            .map(|(i, l)| pcm_core::process::LogLine { seq: i as u64, ts: 0, level: pcm_core::process::detect_level(l), text: l.to_string() })
            .collect()
    }

    fn overview(&self) -> pcm_core::Result<String> {
        let s = self.srv()?;
        let st = self.state().pm.status(&self.id);
        let p = props::read(&s.dir());
        let get = |k: &str| p.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone()).unwrap_or_default();
        let mut o = String::new();
        let _ = writeln!(o, "name: {}", s.name);
        let _ = writeln!(o, "core: {} {}", s.core.label(), s.loader_version);
        let _ = writeln!(o, "minecraft: {}", s.mc_version);
        let _ = writeln!(o, "status: {:?}, uptime {} s", st.status, st.uptime);
        let _ = writeln!(o, "online players: {}", if st.players.is_empty() { "none".into() } else { st.players.join(", ") });
        let _ = writeln!(o, "port: {}", if get("server-port").is_empty() { "25565".into() } else { get("server-port") });
        let _ = writeln!(o, "online-mode: {}  white-list: {}  max-players: {}", get("online-mode"), get("white-list"), get("max-players"));
        let _ = writeln!(o, "memory: {} MB", s.launch.memory_mb);
        let _ = writeln!(o, "java: {}", if s.launch.java_path.is_empty() { "auto".into() } else { s.launch.java_path.clone() });
        let _ = writeln!(o, "supports mods: {}, plugins: {}", s.core.supports_mods(), s.core.supports_plugins());
        let _ = writeln!(o, "auto-restart on crash: {}", s.auto_restart);
        Ok(o)
    }
}

impl Host for H<'_> {
    fn read(&self, c: &ToolCall) -> pcm_core::Result<String> {
        let s = self.srv()?;
        let dir = s.dir();
        match c.name.as_str() {
            "server_overview" => self.overview(),
            "read_server_properties" => {
                let p = props::read(&dir);
                if p.is_empty() {
                    return Ok("server.properties not found or empty (the server creates it on first start)".into());
                }
                Ok(p.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("\n"))
            }
            "console_tail" => {
                let n = c.args.get("lines").and_then(Value::as_u64).unwrap_or(80).clamp(1, 300) as usize;
                let only = c.args.get("problems_only").and_then(Value::as_bool).unwrap_or(false);
                let lines: Vec<String> = self
                    .console()
                    .into_iter()
                    .filter(|l| !only || problem_line(&l.text, l.level))
                    .map(|l| l.text)
                    .collect();
                if lines.is_empty() {
                    return Ok("console is empty (server was not started in this session of the manager)".into());
                }
                Ok(lines[lines.len().saturating_sub(n)..].join("\n"))
            }
            "search_logs" => {
                let q = s_arg(c, "query");
                if q.len() < 2 {
                    return Err(Error::other("query is too short"));
                }
                let hits = pcm_core::logs::search(&dir, &q, 60);
                if hits.is_empty() {
                    return Ok(format!("nothing found for '{q}'"));
                }
                Ok(hits.iter().map(|h| format!("{}:{}: {}", h.rel, h.line, h.text)).collect::<Vec<_>>().join("\n"))
            }
            "analyze_crash" => {
                use pcm_core::analyze;
                let console: String = self.console().iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n");
                let day = std::time::SystemTime::now() - Duration::from_secs(86_400);
                let base = if console.trim().is_empty() { std::fs::read_to_string(dir.join("logs/latest.log")).unwrap_or_default() } else { console };
                let (text, src, path) = analyze::gather(&dir, &base, Some(day));
                if text.trim().is_empty() {
                    return Ok("no logs to analyze".into());
                }
                let report = s.core.supports_mods().then(|| mods::list(&dir, s.core.mod_loader(), &s.mods));
                let a = analyze::run(&src, &path, &text, report.as_ref(), "");
                if a.findings.is_empty() {
                    return Ok("the analyzer found no known problems".into());
                }
                let mut o = String::new();
                for f in a.findings.iter().take(12) {
                    let culprits: Vec<String> = f.culprits.iter().map(|c| c.name.clone()).collect();
                    let _ = writeln!(o, "- [{:?}] {} — {} (hint: {}){}{}", f.severity, f.title, f.detail, f.hint,
                        if culprits.is_empty() { String::new() } else { format!(" mods: {}", culprits.join(", ")) },
                        if f.line.is_empty() { String::new() } else { format!("\n  line: {}", f.line) });
                }
                Ok(o)
            }
            "preflight_checks" => {
                let checks = pcm_core::preflight::run(&s, self.state().pm.is_running(&self.id));
                Ok(checks.iter().map(|c| format!("[{:?}] {}: {}", c.level, c.title, c.detail)).collect::<Vec<_>>().join("\n"))
            }
            "list_mods" => {
                if s.core.supports_plugins() && !s.core.supports_mods() {
                    let r = plugins::list(&dir);
                    let mut o = format!("{} plugins enabled, {} disabled\n", r.enabled_count, r.disabled_count);
                    for p in &r.plugins {
                        let _ = writeln!(o, "- {} {} [{}] file={}{}", p.name, p.version, if p.enabled { "on" } else { "OFF" }, p.file,
                            if p.depend.is_empty() { String::new() } else { format!(" depends: {}", p.depend.join(",")) });
                    }
                    for m in &r.missing {
                        let _ = writeln!(o, "MISSING dependency: {m:?}");
                    }
                    return Ok(o);
                }
                let r = mods::list(&dir, s.core.mod_loader(), &s.mods);
                let mut o = format!("{} mods enabled, {} disabled, {} client-only\n", r.enabled_count, r.disabled_count, r.client_count);
                for m in &r.mods {
                    let _ = write!(o, "- {} ({}) {} [{}] file={}", m.meta.name, m.id, m.meta.version, if m.enabled { "on" } else { "OFF" }, m.file);
                    if let Some(why) = &m.disabled_reason {
                        let _ = write!(o, " disabled-by={why}");
                    }
                    if !m.missing_deps.is_empty() {
                        let _ = write!(o, " MISSING-DEPS={}", m.missing_deps.join(","));
                    }
                    if !m.problems.is_empty() {
                        let _ = write!(o, " problems={}", m.problems.join("; "));
                    }
                    o.push('\n');
                }
                for c in &r.conflicts {
                    let _ = writeln!(o, "CONFLICT: {c:?}");
                }
                Ok(o)
            }
            "list_config_files" => {
                let files = cfgfiles::discover(&dir);
                Ok(files.iter().map(|f| format!("{} — {} ({} bytes)", f.rel, f.title, f.size)).collect::<Vec<_>>().join("\n"))
            }
            "read_config_file" => {
                let rel = s_arg(c, "path");
                let l = cfgfiles::load(&dir, &rel, false)?;
                Ok(ai::clip(&l.text, 10_000))
            }
            "player_lists" => {
                let l = pcm_core::players::lists(&dir);
                let st = self.state().pm.status(&self.id);
                let mut o = String::new();
                let _ = writeln!(o, "whitelist enabled: {}", l.whitelist_on);
                let _ = writeln!(o, "whitelist: {}", l.whitelist.join(", "));
                let _ = writeln!(o, "operators: {}", l.ops.join(", "));
                let _ = writeln!(o, "banned players: {}", l.banned.iter().map(|(n, r)| format!("{n} ({r})")).collect::<Vec<_>>().join(", "));
                let _ = writeln!(o, "banned IPs: {}", l.banned_ips.len());
                let _ = writeln!(o, "online now: {}", st.players.join(", "));
                let ev: Vec<String> = self.console().into_iter().filter(|x| connection_line(&x.text)).map(|x| x.text).collect();
                let _ = writeln!(o, "recent connection events:\n{}", ev[ev.len().saturating_sub(30)..].join("\n"));
                Ok(o)
            }
            "network_info" => {
                let p = props::read(&dir);
                let port = p.iter().find(|(k, _)| k == "server-port").and_then(|(_, v)| v.parse().ok()).unwrap_or(25565);
                let running = self.state().pm.status(&self.id).status == Status::Running;
                let i = pcm_core::network::connect_info(port, running);
                Ok(format!(
                    "local address: {}:{port}\npublic address: {}:{port}\nreachable from internet: {}\nUPnP on router: {}\nCGNAT (grey IP, port forwarding impossible): {}\nnotes: {}",
                    i.local_ip, i.public_ip,
                    match i.reachable { Some(true) => "yes", Some(false) => "NO", None => if running { "unknown" } else { "not checked (server stopped)" } },
                    i.upnp, i.cgnat, i.notes.join("; ")
                ))
            }
            other => Err(Error::other(format!("unknown tool {other}"))),
        }
    }

    fn describe(&self, c: &ToolCall) -> pcm_core::Result<String> {
        if self.read_only {
            return Err(Error::other("changes are not allowed here (read-only chat) — tell the user what to change instead"));
        }
        let s = self.srv()?;
        let dir = s.dir();
        let ru = !en(self.app);
        match c.name.as_str() {
            "set_server_property" => {
                let (k, v) = (s_arg(c, "key"), s_arg(c, "value"));
                if k.is_empty() || k.contains(['=', '\n', ' ']) || v.contains('\n') {
                    return Err(Error::other("bad key or value"));
                }
                let old = props::read(&dir).into_iter().find(|(a, _)| *a == k).map(|(_, v)| v);
                Ok(match (old, ru) {
                    (Some(o), true) => format!("server.properties: {k} = {v} (сейчас {o})"),
                    (Some(o), false) => format!("server.properties: {k} = {v} (now {o})"),
                    (None, true) => format!("server.properties: добавить {k} = {v}"),
                    (None, false) => format!("server.properties: add {k} = {v}"),
                })
            }
            "set_config_value" => {
                let (rel, k, v) = (s_arg(c, "path"), s_arg(c, "key"), s_arg(c, "value"));
                let l = cfgfiles::load(&dir, &rel, !ru)?;
                let e = l.entries.iter().find(|e| e.path == k).ok_or_else(|| Error::other(format!("key '{k}' not found in {rel}; read the file and use the full dotted key")))?;
                if !e.editable {
                    return Err(Error::other("this value can't be edited safely (list or nested block)"));
                }
                Ok(if ru { format!("{rel}: {k} = {v} (сейчас {})", e.value) } else { format!("{rel}: {k} = {v} (now {})", e.value) })
            }
            "run_console_command" => {
                let cmd = s_arg(c, "command").trim_start_matches('/').to_string();
                if cmd.is_empty() || cmd.contains('\n') {
                    return Err(Error::other("empty command"));
                }
                if !self.state().pm.is_running(&self.id) {
                    return Err(Error::other("the server is not running — commands can't be sent"));
                }
                let low = cmd.to_lowercase();
                if low == "stop" || low.starts_with("stop ") {
                    return Err(Error::other("use server_control to stop the server"));
                }
                Ok(if ru { format!("Команда в консоль: /{cmd}") } else { format!("Console command: /{cmd}") })
            }
            "set_mod_enabled" => {
                let file = s_arg(c, "file");
                let on = c.args.get("enabled").and_then(Value::as_bool).ok_or_else(|| Error::other("enabled must be true/false"))?;
                if file.is_empty() || file.contains(['/', '\\']) {
                    return Err(Error::other("bad file name"));
                }
                Ok(match (on, ru) {
                    (true, true) => format!("Включить {file}"),
                    (false, true) => format!("Отключить {file} (файл уберётся в отключённые, не удаляется)"),
                    (true, false) => format!("Enable {file}"),
                    (false, false) => format!("Disable {file} (moved aside, not deleted)"),
                })
            }
            "server_control" => {
                let a = s_arg(c, "action");
                let running = self.state().pm.is_running(&self.id);
                let t = match (a.as_str(), ru) {
                    ("start", _) if running => return Err(Error::other("already running")),
                    ("stop" | "restart", _) if !running => return Err(Error::other("the server is not running")),
                    ("start", true) => "Запустить сервер",
                    ("stop", true) => "Остановить сервер",
                    ("restart", true) => "Перезапустить сервер",
                    ("start", false) => "Start the server",
                    ("stop", false) => "Stop the server",
                    ("restart", false) => "Restart the server",
                    _ => return Err(Error::other("action must be start, stop or restart")),
                };
                Ok(t.to_string())
            }
            other => Err(Error::other(format!("unknown tool {other}"))),
        }
    }

    fn write(&self, c: &ToolCall) -> pcm_core::Result<String> {
        self.describe(c)?;
        let s = self.srv()?;
        let dir = s.dir();
        let st = self.state();
        let restart_note = if st.pm.is_running(&self.id) { " Restart the server for it to take effect." } else { "" };
        match c.name.as_str() {
            "set_server_property" => {
                let (k, v) = (s_arg(c, "key"), s_arg(c, "value"));
                props::write(&dir, &[(k.clone(), v.clone())])?;
                journal(&st, &self.id, "properties", format!("Proot: {k} = {v}"));
                Ok(format!("done: {k}={v}.{restart_note}"))
            }
            "set_config_value" => {
                let (rel, k, v) = (s_arg(c, "path"), s_arg(c, "key"), s_arg(c, "value"));
                cfgfiles::save_changes(&dir, &rel, &[cfgfiles::Change { path: k.clone(), value: v.clone() }])?;
                journal(&st, &self.id, "configs", format!("Proot: {rel}: {k} = {v}"));
                Ok(format!("done: {rel} {k}={v}.{restart_note}"))
            }
            "run_console_command" => {
                let cmd = s_arg(c, "command").trim_start_matches('/').to_string();
                let seq = st.pm.log_buffer(&self.id, 0).last().map(|l| l.seq).unwrap_or(0);
                st.pm.system(&self.id, format!("> {cmd}  (Proot)"));
                crate::social::audit(self.app, &self.id, &cmd, "proot");
                st.pm.send(&self.id, &cmd)?;
                std::thread::sleep(Duration::from_millis(1500));
                let out: Vec<String> = st.pm.log_buffer(&self.id, seq).into_iter().filter(|l| l.level != Level::System).map(|l| l.text).take(20).collect();
                Ok(if out.is_empty() { "sent; no console output".into() } else { format!("sent; console output:\n{}", out.join("\n")) })
            }
            "set_mod_enabled" => {
                let file = s_arg(c, "file");
                let on = c.args.get("enabled").and_then(Value::as_bool).unwrap_or(false);
                if s.core.supports_plugins() && !s.core.supports_mods() {
                    plugins::set_enabled(&dir, &file, on, "proot")?;
                } else {
                    mods::set_enabled(&dir, &file, on, "user", "Proot")?;
                }
                journal(&st, &self.id, if s.core.supports_mods() { "mods" } else { "plugins" }, format!("Proot: {} {file}", if on { "включён" } else { "отключён" }));
                Ok(format!("done.{restart_note}"))
            }
            "server_control" => {
                let a = s_arg(c, "action");
                let r = match a.as_str() {
                    "start" => crate::commands::start_blocking(self.app, &self.id, true),
                    "restart" => crate::commands::restart_blocking(self.app, &self.id),
                    _ => {
                        let t = s.launch.stop_timeout_sec.max(10) as u64;
                        st.pm.stop_and_wait(&self.id, Duration::from_secs(t)).map_err(|e| e.to_string())
                    }
                };
                r.map_err(Error::other)?;
                if a != "stop" {
                    // дождаться запуска, чтобы модель могла посмотреть, что вышло
                    for _ in 0..90 {
                        std::thread::sleep(Duration::from_secs(1));
                        match st.pm.status(&self.id).status {
                            Status::Running => return Ok("server is running now".into()),
                            Status::Crashed | Status::Stopped => return Ok("the server stopped/crashed during start — check console_tail / analyze_crash".into()),
                            _ => {}
                        }
                    }
                    return Ok("still starting after 90 s".into());
                }
                Ok("stopped".into())
            }
            other => Err(Error::other(format!("unknown tool {other}"))),
        }
    }

    fn progress(&self, text: &str) {
        let _ = self.app.emit("pcm://proot", Progress { id: self.id.clone(), text: text.to_string() });
    }

    fn cancelled(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

/// Краткая сводка для системной подсказки (её видят и модели без инструментов).
fn snapshot(h: &H) -> String {
    let mut o = h.overview().unwrap_or_default();
    let problems: Vec<String> = h
        .console()
        .into_iter()
        .filter(|l| problem_line(&l.text, l.level) || connection_line(&l.text))
        .map(|l| l.text)
        .collect();
    if !problems.is_empty() {
        let _ = writeln!(o, "recent warnings/errors/connection events in console:\n{}", problems[problems.len().saturating_sub(25)..].join("\n"));
    }
    ai::redact(&ai::clip(&o, 6000))
}

fn settings(app: &AppHandle) -> AiSettings {
    app.state::<AppState>().config.lock().unwrap().ai.clone()
}

fn view_of(app: &AppHandle, id: &str) -> ProotView {
    let p = app.state::<Proot>();
    let sessions = p.sessions.lock().unwrap();
    let sess = sessions.get(id);
    let busy = p.busy.lock().unwrap().contains_key(id);
    let s = settings(app);
    ProotView {
        view: sess.map(|s| s.view.clone()).unwrap_or_default(),
        pending: sess.and_then(|s| s.pending().cloned()),
        busy,
        unavailable: s.ready().err().unwrap_or_default(),
        no_tools: sess.map(|s| s.no_tools).unwrap_or(false),
        name: "Proot".into(),
    }
}

/// Выполнить шаг диалога: забрать сессию, поработать без блокировки, вернуть.
fn with_session(app: &AppHandle, id: &str, read_only: bool, f: impl FnOnce(&AiSettings, &str, &mut Session, &H, bool) -> pcm_core::Result<()>) -> R<()> {
    let s = settings(app);
    s.ready()?;
    let p = app.state::<Proot>();
    let stop = Arc::new(AtomicBool::new(false));
    {
        let mut busy = p.busy.lock().unwrap();
        if busy.contains_key(id) {
            return Err("Proot ещё думает над прошлым вопросом".into());
        }
        busy.insert(id.to_string(), stop.clone());
    }
    let mut sess = p.sessions.lock().unwrap().remove(id).unwrap_or_default();
    let host = H { app, id: id.to_string(), stop, read_only };
    let en = en(app);
    let system = ai::system_prompt(&snapshot(&host), en, s.allow_actions && !read_only, !sess.no_tools);
    let r = f(&s, &system, &mut sess, &host, en);
    if let Err(e) = &r {
        sess.view.push(ai::ViewItem { kind: "error".into(), text: e.to_string(), status: String::new(), detail: String::new() });
    }
    p.sessions.lock().unwrap().insert(id.to_string(), sess);
    p.busy.lock().unwrap().remove(id);
    Ok(())
}

// ===================================================================== команды

#[tauri::command]
pub fn proot_view(app: AppHandle, id: String) -> ProotView {
    view_of(&app, &id)
}

#[tauri::command]
pub async fn proot_ask(app: AppHandle, id: String, text: String) -> R<ProotView> {
    bg(move || {
        let q: String = text.trim().chars().take(4000).collect();
        if q.is_empty() {
            return Err("пустой вопрос".into());
        }
        with_session(&app, &id, false, |s, sys, sess, h, en| ai::ask(s, sys, sess, h, &q, en))?;
        Ok(view_of(&app, &id))
    })
    .await
}

#[tauri::command]
pub async fn proot_decide(app: AppHandle, id: String, approve: bool) -> R<ProotView> {
    bg(move || {
        with_session(&app, &id, false, |s, sys, sess, h, en| ai::decide(s, sys, sess, h, approve, en))?;
        Ok(view_of(&app, &id))
    })
    .await
}

#[tauri::command]
pub fn proot_stop(app: AppHandle, id: String) {
    if let Some(f) = app.state::<Proot>().busy.lock().unwrap().get(&id) {
        f.store(true, Ordering::Relaxed);
    }
}

#[tauri::command]
pub fn proot_reset(app: AppHandle, id: String) -> ProotView {
    let p = app.state::<Proot>();
    if !p.busy.lock().unwrap().contains_key(&id) {
        p.sessions.lock().unwrap().remove(&id);
    }
    view_of(&app, &id)
}

#[tauri::command]
pub async fn proot_models(settings: AiSettings) -> R<Vec<String>> {
    bg(move || ai::list_models(&settings).map_err(|e| e.to_string())).await
}

/// Сохранить настройки ИИ (ключ хранится зашифрованным).
#[tauri::command]
pub fn proot_save_settings(app: AppHandle, settings: AiSettings) -> R<()> {
    let state = app.state::<AppState>();
    {
        let mut c = state.config.lock().unwrap();
        let mut s = settings;
        s.api_key = s.api_key.trim().to_string();
        s.base_url = s.base_url.trim().to_string();
        s.model = s.model.trim().to_string();
        c.ai = s;
    }
    state.save()
}

/// Проверка: короткий запрос без инструментов.
#[tauri::command]
pub async fn proot_test(settings: AiSettings) -> R<String> {
    bg(move || {
        let mut s = settings;
        s.enabled = true;
        s.ready()?;
        let r = ai::complete(&s, "You are a connection test. Reply with exactly: OK", &[ai::Msg::user("ping")], &[]).map_err(|e| e.to_string())?;
        Ok(r.text.trim().chars().take(200).collect())
    })
    .await
}

/// Вопрос из Telegram: только чтение, отдельная сессия, ответ текстом.
pub fn ask_readonly(app: &AppHandle, id: &str, question: &str) -> Result<String, String> {
    let key = format!("tg:{id}");
    let s = settings(app);
    s.ready()?;
    let p = app.state::<Proot>();
    let mut sess = p.sessions.lock().unwrap().remove(&key).unwrap_or_default();
    let host = H { app, id: id.to_string(), stop: Arc::new(AtomicBool::new(false)), read_only: true };
    let en = en(app);
    let system = ai::system_prompt(&snapshot(&host), en, false, !sess.no_tools);
    let mut ro = s.clone();
    ro.allow_actions = false;
    let before = sess.view.len();
    let r = ai::ask(&ro, &system, &mut sess, &host, question, en);
    // в Telegram держим короткую память
    if sess.history.len() > 30 {
        sess = Session::default();
    }
    let answer = sess.view[before..].iter().filter(|v| v.kind == "assistant").map(|v| v.text.clone()).collect::<Vec<_>>().join("\n\n");
    p.sessions.lock().unwrap().insert(key, sess);
    r.map_err(|e| e.to_string())?;
    Ok(if answer.is_empty() { "…".into() } else { answer })
}

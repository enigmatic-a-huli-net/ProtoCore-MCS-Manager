//! Команды, которые вызывает интерфейс (`invoke("имя", {...})`).
//! Тяжёлая работа выполняется в фоновом потоке, чтобы окно не подвисало.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use pcm_core::backup::{self, BackupResult, Progress, Repo, ResticStatus, Snapshot};
use pcm_core::config::{AppPaths, Config, ServerEntry, Theme};
use pcm_core::detect::{self, Detection};
use pcm_core::mods::{self, ModReport, MovedMod};
use pcm_core::plugins::{self, PluginReport};
use pcm_core::process::{LogLine, Metrics, StatusInfo};
use pcm_core::{launch, props, update, util};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::state::{AppState, BusyGuard};

pub type R<T> = Result<T, String>;

fn e<E: ToString>(err: E) -> String {
    err.to_string()
}

/// Запускает замыкание в фоне и ждёт результат, не блокируя окно.
pub async fn bg<T: Send + 'static>(f: impl FnOnce() -> R<T> + Send + 'static) -> R<T> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(e)?
}

/// Запись в журнал изменений сервера.
pub fn journal(state: &AppState, id: &str, kind: &str, text: impl Into<String>) {
    let _ = pcm_core::changes::record(&state.paths.data, id, kind, text);
}

fn on_off(enabled: bool) -> &'static str {
    if enabled {
        "Включён"
    } else {
        "Выключен"
    }
}

fn server_of(state: &AppState, id: &str) -> R<ServerEntry> {
    state
        .config
        .lock()
        .unwrap()
        .server(id)
        .cloned()
        .ok_or_else(|| format!("сервер не найден: {id}"))
}

// ===================================================================== общее состояние

#[derive(Serialize)]
pub struct Snapshot0 {
    config: Config,
    paths: AppPaths,
    statuses: HashMap<String, StatusInfo>,
    restic: ResticStatus,
    version: &'static str,
    os: &'static str,
}

#[tauri::command]
pub async fn get_state(app: AppHandle) -> R<Snapshot0> {
    bg(move || {
        let state = app.state::<AppState>();
        let config = state.config.lock().unwrap().clone();
        let statuses = config.servers.iter().map(|s| (s.id.clone(), state.pm.status(&s.id))).collect();
        Ok(Snapshot0 {
            restic: backup::status(&state.paths),
            paths: state.paths.clone(),
            statuses,
            config,
            version: env!("CARGO_PKG_VERSION"),
            os: std::env::consts::OS,
        })
    })
    .await
}

#[derive(Deserialize)]
pub struct AppSettings {
    language: String,
    theme: Theme,
    close_to_tray: bool,
    console_lines: usize,
    check_updates: bool,
    #[serde(default)]
    curseforge_key: String,
    #[serde(default)]
    servers_root: String,
    #[serde(default = "yes")]
    network_monitor: bool,
    #[serde(default)]
    notify: Option<pcm_core::notify::NotifySettings>,
}

fn yes() -> bool {
    true
}

#[tauri::command]
pub fn save_settings(state: State<AppState>, settings: AppSettings) -> R<()> {
    {
        let mut c = state.config.lock().unwrap();
        c.language = settings.language;
        c.theme = settings.theme;
        c.close_to_tray = settings.close_to_tray;
        c.console_lines = settings.console_lines.clamp(500, 50_000);
        c.check_updates = settings.check_updates;
        c.curseforge_key = catalog_key(&settings.curseforge_key);
        c.servers_root = settings.servers_root.trim().to_string();
        c.network_monitor = settings.network_monitor;
        if let Some(mut n) = settings.notify {
            n.telegram_token = n.telegram_token.trim().to_string();
            n.telegram_chat = n.telegram_chat.trim().to_string();
            n.discord_webhook = n.discord_webhook.trim().to_string();
            c.notify = n;
        }
    }
    state.save()
}

#[derive(Serialize)]
pub struct Branding {
    logo: Option<String>,
    splash: Option<String>,
}

/// Свой логотип и GIF загрузки: файлы branding/logo.* и branding/splash.* рядом с .exe.
#[tauri::command]
pub async fn get_branding(app: AppHandle) -> R<Branding> {
    bg(move || {
        let dir = app.state::<AppState>().paths.branding.clone();
        let find = |stem: &str| -> Option<String> {
            ["gif", "webp", "png", "svg", "jpg", "jpeg"]
                .iter()
                .map(|ext| dir.join(format!("{stem}.{ext}")))
                .find(|p| p.is_file())
                .and_then(|p| util::file_to_data_uri(&p))
        };
        Ok(Branding { logo: find("logo"), splash: find("splash") })
    })
    .await
}

// ===================================================================== серверы

#[tauri::command]
pub async fn detect_folder(path: String) -> R<Detection> {
    bg(move || Ok(detect::detect(&PathBuf::from(path)))).await
}

fn apply_detection(s: &mut ServerEntry, d: &Detection) {
    if !s.core_override {
        s.core = d.core;
    }
    if !d.mc_version.is_empty() {
        s.mc_version = d.mc_version.clone();
    }
    s.loader_version = d.loader_version.clone();
}

#[tauri::command]
pub async fn add_server(app: AppHandle, path: String, name: Option<String>) -> R<ServerEntry> {
    bg(move || {
        let state = app.state::<AppState>();
        let dir = PathBuf::from(&path);
        if !dir.is_dir() {
            return Err("папка не найдена".into());
        }
        {
            let c = state.config.lock().unwrap();
            if c.servers.iter().any(|s| PathBuf::from(&s.path) == dir) {
                return Err("этот сервер уже в списке".into());
            }
        }
        let d = detect::detect(&dir);
        let mut s = ServerEntry {
            id: util::short_id(),
            name: name
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| util::file_name(&dir)),
            path,
            ..Default::default()
        };
        s.backup.password = util::random_password();
        apply_detection(&mut s, &d);
        // нашли run.bat и нет jar — по умолчанию запускаем через скрипт
        if matches!(d.target, detect::LaunchTarget::None) {
            if let Some(script) = d.scripts.iter().find(|x| x.ends_with(".bat") || x.ends_with(".sh")) {
                s.launch.mode = pcm_core::config::LaunchMode::Script;
                s.launch.script = script.clone();
            }
        }
        {
            let mut c = state.config.lock().unwrap();
            c.selected = s.id.clone();
            c.servers.push(s.clone());
        }
        state.save()?;
        Ok(s)
    })
    .await
}

#[tauri::command]
pub fn remove_server(state: State<AppState>, id: String) -> R<()> {
    if state.pm.is_running(&id) {
        return Err("сначала останови сервер".into());
    }
    {
        let mut c = state.config.lock().unwrap();
        c.servers.retain(|s| s.id != id);
        if c.selected == id {
            c.selected = c.servers.first().map(|s| s.id.clone()).unwrap_or_default();
        }
    }
    // файлы сервера и снапшоты не удаляются — только запись из списка
    state.save()
}

#[tauri::command]
pub fn select_server(state: State<AppState>, id: String) -> R<()> {
    state.config.lock().unwrap().selected = id;
    state.save()
}

#[tauri::command]
pub fn reorder_servers(state: State<AppState>, ids: Vec<String>) -> R<()> {
    {
        let mut c = state.config.lock().unwrap();
        c.servers.sort_by_key(|s| ids.iter().position(|i| i == &s.id).unwrap_or(usize::MAX));
    }
    state.save()
}

/// Сохранить настройки сервера целиком (из формы в интерфейсе).
#[tauri::command]
pub fn update_server(state: State<AppState>, server: ServerEntry) -> R<ServerEntry> {
    let mut c = state.config.lock().unwrap();
    let s = c.server_mut(&server.id).ok_or("сервер не найден")?;
    let password = s.backup.password.clone();
    let before = s.clone();
    *s = server;
    if s.backup.password.is_empty() {
        s.backup.password = password; // пароль из интерфейса не приходит пустым по ошибке
    }
    let out = s.clone();
    drop(c);
    state.save()?;
    // что поменялось в важных настройках
    let mut what = Vec::new();
    if before.launch.memory_mb != out.launch.memory_mb {
        what.push(format!("память {} → {} МБ", before.launch.memory_mb, out.launch.memory_mb));
    }
    if before.launch.jvm_preset != out.launch.jvm_preset || before.launch.extra_jvm_args != out.launch.extra_jvm_args {
        what.push("флаги JVM".to_string());
    }
    if before.launch.java_path != out.launch.java_path {
        what.push("путь к Java".to_string());
    }
    if before.launch.mode != out.launch.mode || before.launch.script != out.launch.script {
        what.push("способ запуска".to_string());
    }
    if before.core != out.core || before.mc_version != out.mc_version {
        what.push(format!("ядро/версия: {} {}", out.core.label(), out.mc_version));
    }
    if !what.is_empty() {
        journal(&state, &out.id, "settings", format!("Настройки запуска: {}", what.join(", ")));
    }
    Ok(out)
}

#[tauri::command]
pub async fn redetect_server(app: AppHandle, id: String) -> R<(ServerEntry, Detection)> {
    bg(move || {
        let state = app.state::<AppState>();
        let mut s = server_of(&state, &id)?;
        let d = detect::detect(&s.dir());
        apply_detection(&mut s, &d);
        {
            let mut c = state.config.lock().unwrap();
            if let Some(x) = c.server_mut(&id) {
                *x = s.clone();
            }
        }
        state.save()?;
        Ok((s, d))
    })
    .await
}

#[tauri::command]
pub fn launch_preview(state: State<AppState>, id: String) -> R<String> {
    let s = server_of(&state, &id)?;
    launch::build(&s).map(|c| c.display).map_err(e)
}

#[tauri::command]
pub fn accept_eula(state: State<AppState>, id: String) -> R<()> {
    let s = server_of(&state, &id)?;
    std::fs::write(
        s.dir().join("eula.txt"),
        "# https://aka.ms/MinecraftEULA\n# принято через ProtoCore-MCS-Manager\neula=true\n",
    )
    .map_err(e)
}

#[tauri::command]
pub fn read_properties(state: State<AppState>, id: String) -> R<Vec<(String, String)>> {
    let s = server_of(&state, &id)?;
    Ok(props::read(&s.dir()))
}

#[tauri::command]
pub fn write_properties(state: State<AppState>, id: String, changes: Vec<(String, String)>) -> R<()> {
    let s = server_of(&state, &id)?;
    props::write(&s.dir(), &changes).map_err(e)?;
    let list = changes.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(", ");
    journal(&state, &id, "props", format!("server.properties: {list}"));
    Ok(())
}

// ===================================================================== процесс

#[derive(Clone, Serialize)]
struct BackupEvent {
    id: String,
    phase: &'static str,
    progress: Option<Progress>,
    message: String,
}

fn emit_backup(app: &AppHandle, id: &str, phase: &'static str, progress: Option<Progress>, message: String) {
    let _ = app.emit("pcm://backup", BackupEvent { id: id.into(), phase, progress, message });
}

/// Снапшот с событиями прогресса для интерфейса.
fn snapshot_with_events(app: &AppHandle, server: &ServerEntry, tag: &str) -> R<BackupResult> {
    let state = app.state::<AppState>();
    let repo = Repo::for_server(&state.paths, server).map_err(e)?;
    emit_backup(app, &server.id, "start", None, tag.into());
    let mut last = std::time::Instant::now();
    let res = backup::backup_safely(&state.pm, &repo, server, &["pcm", tag], |p| {
        if last.elapsed() > Duration::from_millis(250) {
            emit_backup(app, &server.id, "progress", Some(p), String::new());
            last = std::time::Instant::now();
        }
    });
    match &res {
        Ok(r) => {
            emit_backup(app, &server.id, "done", None, r.snapshot_id.clone());
            // чистка старых снапшотов — в фоне, она может занять время
            let policy = server.backup.clone();
            std::thread::spawn(move || {
                let _ = repo.apply_retention(&policy);
            });
        }
        Err(err) => {
            emit_backup(app, &server.id, "error", None, err.to_string());
            if app.state::<AppState>().config.lock().unwrap().notify.on_backup_fail {
                crate::social::notify(app, &format!("backup:{}", server.id), Duration::from_secs(600), format!("⚠ Снапшот «{}» не удался: {err}", server.name));
            }
        }
    }
    res.map_err(e)
}

/// Запуск без проверки «занятости» (для вызова изнутри других операций).
fn start_inner(app: &AppHandle, id: &str, allow_snapshot: bool) -> R<()> {
    let state = app.state::<AppState>();
    let s = server_of(&state, id)?;
    if state.pm.is_running(id) {
        return Err("сервер уже запущен".into());
    }
    let d = detect::detect(&s.dir());
    if !d.eula_accepted && s.core != detect::CoreKind::Unknown {
        return Err("EULA_REQUIRED".into());
    }

    // 0. проверка перед запуском: то, из-за чего сервер точно не запустится
    let checks = pcm_core::preflight::run(&s, false);
    let blocking = pcm_core::preflight::blocking(&checks);
    if !blocking.is_empty() {
        for c in &blocking {
            state.pm.system(id, format!("⛔ {}: {}", c.title, c.detail));
        }
        return Err(format!("Запуск отменён: {}", blocking.iter().map(|c| c.title.clone()).collect::<Vec<_>>().join("; ")));
    }
    for c in checks.iter().filter(|c| c.level == pcm_core::preflight::Level::Warn && c.id != "eula") {
        state.pm.system(id, format!("⚠ {}: {}", c.title, c.detail));
    }

    // 0.5 баг-трекер: обновить jar и настройки. «Активным» (напоминания) он станет,
    // когда мод/плагин напишет в лог, что загрузился (см. social::on_log).
    {
        let social = app.state::<crate::social::Social>();
        social.report_active.lock().unwrap().remove(id);
        if s.report.enabled {
            match pcm_core::reports::choose(&s) {
                Ok(choice) => {
                    let lang = state.config.lock().unwrap().language.clone();
                    match pcm_core::reports::install(&s.dir(), &choice).and_then(|_| pcm_core::reports::write_settings(&s, &lang)) {
                        Ok(()) => {
                            if let (Some(b), false) = (choice.build, choice.exact) {
                                state.pm.system(
                                    id,
                                    format!(
                                        "ℹ Баг-трекер: точной сборки под Minecraft {} нет — ставлю ближайшую ({}). Если сервер с ней не запустится, менеджер уберёт её сам",
                                        s.mc_version, b.label
                                    ),
                                );
                            }
                        }
                        Err(err) => state.pm.system(id, format!("⚠ Баг-трекер: {err}")),
                    }
                }
                Err(why) => state.pm.system(id, format!("⚠ Баг-трекер не поставить: {why}")),
            }
        }
    }

    // 1. убрать клиентские моды
    if s.mods.auto_disable_client && s.core.supports_mods() && s.dir().join(mods::ENABLED_DIR).is_dir() {
        match mods::disable_client_mods(&s.dir(), s.core.mod_loader(), &s.mods, s.mods.disable_blacklisted) {
            Ok(moved) if !moved.is_empty() => {
                for m in &moved {
                    state.pm.system(id, format!("🧹 Клиентский мод отключён: {} ({})", m.name, m.reason));
                    journal(&state, id, "mods", format!("Перед запуском убран клиентский мод: {}", m.file));
                }
            }
            Ok(_) => {}
            Err(err) => state.pm.system(id, format!("⚠ Не удалось проверить клиентские моды: {err}")),
        }
    }

    // 2. снапшот перед запуском
    if allow_snapshot && s.backup.snapshot_on_start {
        if backup::find_restic(&state.paths).is_none() {
            state.pm.system(id, "⚠ Снапшот пропущен: restic не скачан (вкладка «Бэкапы»)");
        } else {
            state.pm.system(id, "💾 Снапшот перед запуском…");
            match snapshot_with_events(app, &s, "on-start") {
                Ok(r) => state.pm.system(
                    id,
                    format!(
                        "💾 Снапшот {} готов: добавлено {} за {:.1} с",
                        &r.snapshot_id[..8.min(r.snapshot_id.len())],
                        backup::human_bytes(r.data_added),
                        r.seconds
                    ),
                ),
                Err(err) => state.pm.system(id, format!("⚠ Снапшот не удался, запускаю без него: {err}")),
            }
        }
    }

    // 3. запуск
    let cmd = launch::build(&s).map_err(e)?;
    state.pm.start(id, &cmd).map_err(e)
}

pub fn start_blocking(app: &AppHandle, id: &str, allow_snapshot: bool) -> R<()> {
    let state = app.state::<AppState>();
    let _g = BusyGuard::acquire(&state, id)?;
    start_inner(app, id, allow_snapshot)
}

#[tauri::command]
pub async fn start_server(app: AppHandle, id: String) -> R<()> {
    bg(move || {
        app.state::<AppState>().quarantine_rounds.lock().unwrap().remove(&id);
        start_blocking(&app, &id, true)
    })
    .await
}

#[tauri::command]
pub async fn stop_server(app: AppHandle, id: String) -> R<()> {
    bg(move || {
        let state = app.state::<AppState>();
        let t = server_of(&state, &id)?.launch.stop_timeout_sec.max(10);
        state.pm.stop(&id, Duration::from_secs(t as u64)).map_err(e)
    })
    .await
}

#[tauri::command]
pub fn kill_server(state: State<AppState>, id: String) -> R<()> {
    state.pm.kill(&id).map_err(e)
}

pub fn restart_blocking(app: &AppHandle, id: &str) -> R<()> {
    let state = app.state::<AppState>();
    let _g = BusyGuard::acquire(&state, id)?;
    let t = server_of(&state, id)?.launch.stop_timeout_sec.max(10);
    state.pm.system(id, "↻ Перезапуск…");
    state.pm.stop_and_wait(id, Duration::from_secs(t as u64)).map_err(e)?;
    start_inner(app, id, true)
}

#[tauri::command]
pub async fn restart_server(app: AppHandle, id: String) -> R<()> {
    bg(move || restart_blocking(&app, &id)).await
}

pub fn backup_blocking(app: &AppHandle, id: &str, tag: &str) -> R<BackupResult> {
    let state = app.state::<AppState>();
    let _g = BusyGuard::acquire(&state, id)?;
    let s = server_of(&state, id)?;
    snapshot_with_events(app, &s, tag)
}

#[tauri::command]
pub fn get_monitor(app: AppHandle, id: String) -> crate::scheduler::MonitorInfo {
    crate::scheduler::info(&app, &id)
}

#[tauri::command]
pub fn send_command(app: AppHandle, state: State<AppState>, id: String, command: String) -> R<()> {
    state.pm.system(&id, format!("> {}", command.trim()));
    crate::social::audit(&app, &id, command.trim(), "console");
    state.pm.send(&id, &command).map_err(e)
}

#[tauri::command]
pub fn get_log(state: State<AppState>, id: String, after: u64) -> Vec<LogLine> {
    state.pm.log_buffer(&id, after)
}

#[tauri::command]
pub fn clear_log(state: State<AppState>, id: String) {
    state.pm.clear_log(&id)
}

#[tauri::command]
pub async fn get_metrics(app: AppHandle, id: String) -> R<Metrics> {
    bg(move || Ok(app.state::<AppState>().pm.metrics(&id))).await
}

// ===================================================================== моды и плагины

#[tauri::command]
pub async fn list_mods(app: AppHandle, id: String) -> R<ModReport> {
    bg(move || {
        let state = app.state::<AppState>();
        let s = server_of(&state, &id)?;
        Ok(mods::list(&s.dir(), s.core.mod_loader(), &s.mods))
    })
    .await
}

#[tauri::command]
pub async fn set_mod_enabled(app: AppHandle, id: String, file: String, enabled: bool) -> R<()> {
    bg(move || {
        let state = app.state::<AppState>();
        let s = server_of(&state, &id)?;
        mods::set_enabled(&s.dir(), &file, enabled, "user", "").map_err(e)?;
        journal(&state, &id, "mods", format!("{} мод: {file}", on_off(enabled)));
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn set_mods_enabled(app: AppHandle, id: String, files: Vec<String>, enabled: bool) -> R<()> {
    bg(move || {
        let state = app.state::<AppState>();
        let s = server_of(&state, &id)?;
        for f in &files {
            mods::set_enabled(&s.dir(), f, enabled, "user", "").map_err(e)?;
        }
        journal(&state, &id, "mods", format!("{} моды ({}): {}", if enabled { "Включены" } else { "Выключены" }, files.len(), files.join(", ")));
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn disable_client_mods(app: AppHandle, id: String, include_likely: bool) -> R<Vec<MovedMod>> {
    bg(move || {
        let state = app.state::<AppState>();
        let s = server_of(&state, &id)?;
        let moved = mods::disable_client_mods(&s.dir(), s.core.mod_loader(), &s.mods, include_likely).map_err(e)?;
        if !moved.is_empty() {
            journal(&state, &id, "mods", format!("Убраны клиентские моды: {}", moved.iter().map(|m| m.file.clone()).collect::<Vec<_>>().join(", ")));
        }
        Ok(moved)
    })
    .await
}

#[tauri::command]
pub async fn list_plugins(app: AppHandle, id: String) -> R<PluginReport> {
    bg(move || {
        let state = app.state::<AppState>();
        let s = server_of(&state, &id)?;
        Ok(plugins::list(&s.dir()))
    })
    .await
}

#[tauri::command]
pub async fn set_plugin_enabled(app: AppHandle, id: String, file: String, enabled: bool) -> R<()> {
    bg(move || {
        let state = app.state::<AppState>();
        let s = server_of(&state, &id)?;
        plugins::set_enabled(&s.dir(), &file, enabled, "user").map_err(e)?;
        journal(&state, &id, "plugins", format!("{} плагин: {file}", on_off(enabled)));
        Ok(())
    })
    .await
}

// ===================================================================== бэкапы

#[tauri::command]
pub async fn download_restic(app: AppHandle) -> R<ResticStatus> {
    bg(move || {
        let state = app.state::<AppState>();
        backup::download_restic(&state.paths).map_err(e)?;
        Ok(backup::status(&state.paths))
    })
    .await
}

#[tauri::command]
pub async fn restic_status(app: AppHandle) -> R<ResticStatus> {
    bg(move || Ok(backup::status(&app.state::<AppState>().paths))).await
}

#[derive(Serialize)]
pub struct SnapshotList {
    snapshots: Vec<Snapshot>,
    repo_path: String,
    repo_size: u64,
}

#[tauri::command]
pub async fn list_snapshots(app: AppHandle, id: String) -> R<SnapshotList> {
    bg(move || {
        let state = app.state::<AppState>();
        let s = server_of(&state, &id)?;
        let repo_path = s.restic_repo(&state.paths).to_string_lossy().to_string();
        match Repo::for_server(&state.paths, &s) {
            Ok(repo) => Ok(SnapshotList { snapshots: repo.snapshots().map_err(e)?, repo_size: repo.size_on_disk(), repo_path }),
            Err(_) => Ok(SnapshotList { snapshots: vec![], repo_size: 0, repo_path }),
        }
    })
    .await
}

#[tauri::command]
pub async fn backup_now(app: AppHandle, id: String) -> R<BackupResult> {
    bg(move || {
        backup_blocking(&app, &id, "manual")
    })
    .await
}

#[tauri::command]
pub async fn delete_snapshot(app: AppHandle, id: String, snapshot: String) -> R<()> {
    bg(move || {
        let state = app.state::<AppState>();
        let _g = BusyGuard::acquire(&state, &id)?;
        let s = server_of(&state, &id)?;
        Repo::for_server(&state.paths, &s).map_err(e)?.delete_snapshot(&snapshot).map_err(e)
    })
    .await
}

/// Откат одной кнопкой: остановка → снапшот текущего состояния → восстановление → запуск.
#[tauri::command]
pub async fn rollback(app: AppHandle, id: String, snapshot: String, start_after: bool) -> R<()> {
    bg(move || {
        let state = app.state::<AppState>();
        let _g = BusyGuard::acquire(&state, &id)?;
        let s = server_of(&state, &id)?;
        let repo = Repo::for_server(&state.paths, &s).map_err(e)?;
        let snap = repo
            .snapshots()
            .map_err(e)?
            .into_iter()
            .find(|x| x.id == snapshot || x.short_id == snapshot)
            .ok_or("снапшот не найден")?;

        let was_running = state.pm.is_running(&id);
        if was_running {
            state.pm.system(&id, "⏪ Откат: останавливаю сервер…");
            state
                .pm
                .stop_and_wait(&id, Duration::from_secs(s.launch.stop_timeout_sec.max(10) as u64))
                .map_err(e)?;
        }
        state.pm.system(&id, "⏪ Откат: снапшот текущего состояния (на всякий случай)…");
        snapshot_with_events(&app, &s, "pre-rollback")?;
        state.pm.system(&id, format!("⏪ Откат: восстанавливаю {} от {}…", snap.short_id, snap.time));
        emit_backup(&app, &id, "restore", None, snap.short_id.clone());
        repo.restore(&snap, &s.dir(), &s.backup.excludes).map_err(e)?;
        emit_backup(&app, &id, "restored", None, snap.short_id.clone());
        state.pm.system(&id, "✔ Откат завершён");
        journal(&state, &id, "backup", format!("Откат к снапшоту {} от {}", snap.short_id, snap.time.chars().take(16).collect::<String>()));
        if start_after || was_running {
            // свежий снапшот только что сделан — повторный при запуске не нужен
            start_inner(&app, &id, false)?;
        }
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn check_repo(app: AppHandle, id: String) -> R<String> {
    bg(move || {
        let state = app.state::<AppState>();
        let s = server_of(&state, &id)?;
        Repo::for_server(&state.paths, &s).map_err(e)?.check().map_err(e)
    })
    .await
}

// ===================================================================== обновление менеджера

#[tauri::command]
pub async fn check_update(app: AppHandle) -> R<update::UpdateInfo> {
    bg(move || {
        let repo = app.state::<AppState>().config.lock().unwrap().update_repo.clone();
        update::check(&repo, env!("CARGO_PKG_VERSION")).map_err(e)
    })
    .await
}

#[derive(Clone, Serialize)]
struct UpdateProgress {
    done: u64,
    total: u64,
}

/// Скачать, подготовить замену и закрыть менеджер (серверы мягко останавливаются).
#[tauri::command]
pub async fn install_update(app: AppHandle) -> R<()> {
    bg(move || {
        let state = app.state::<AppState>();
        let repo = state.config.lock().unwrap().update_repo.clone();
        let info = update::check(&repo, env!("CARGO_PKG_VERSION")).map_err(e)?;
        if !info.available {
            return Err("уже установлена последняя версия".into());
        }
        let mut last = std::time::Instant::now();
        update::download(&info, |done, total| {
            if last.elapsed() > Duration::from_millis(150) || done == total {
                let _ = app.emit("pcm://update", UpdateProgress { done, total });
                last = std::time::Instant::now();
            }
        })
        .map_err(e)?;
        update::apply(&state.paths).map_err(e)?;
        crate::quit(&app);
        Ok(())
    })
    .await
}

// ===================================================================== диагностика

/// source: "auto" (свежий краш-репорт + консоль), "crash", "latest" (logs/latest.log), "console"
#[tauri::command]
pub async fn analyze_logs(app: AppHandle, id: String, source: String) -> R<pcm_core::analyze::Analysis> {
    bg(move || {
        use pcm_core::analyze;
        let state = app.state::<AppState>();
        let s = server_of(&state, &id)?;
        let dir = s.dir();
        let console: String = state.pm.log_buffer(&id, 0).iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n");
        let (text, src, path) = match source.as_str() {
            "crash" => {
                let p = analyze::latest_crash_report(&dir).ok_or("краш-репортов нет")?;
                (std::fs::read_to_string(&p).map_err(e)?, "crash".to_string(), p.to_string_lossy().to_string())
            }
            "latest" => {
                let p = dir.join("logs/latest.log");
                (std::fs::read_to_string(&p).map_err(|_| "logs/latest.log не найден".to_string())?, "latest".into(), p.to_string_lossy().to_string())
            }
            "console" => (console, "console".into(), String::new()),
            _ => {
                // авто: краш-репорт за последние сутки + консоль; если консоль пустая — latest.log
                let day = std::time::SystemTime::now() - Duration::from_secs(86_400);
                let base = if console.trim().is_empty() {
                    std::fs::read_to_string(dir.join("logs/latest.log")).unwrap_or_default()
                } else {
                    console
                };
                analyze::gather(&dir, &base, Some(day))
            }
        };
        if text.trim().is_empty() {
            return Err("лог пуст — запусти сервер или выбери другой источник".into());
        }
        let report = s.core.supports_mods().then(|| mods::list(&dir, s.core.mod_loader(), &s.mods));
        let header = format!(
            "== ProtoCore-MCS-Manager {} · {} {} · Minecraft {} · источник: {} ==",
            env!("CARGO_PKG_VERSION"),
            s.core.label(),
            s.loader_version,
            s.mc_version,
            if path.is_empty() { src.clone() } else { path.clone() }
        );
        Ok(analyze::run(&src, &path, &text, report.as_ref(), &header))
    })
    .await
}

/// Сохраняет сжатый лог в папку сервера и возвращает путь.
#[tauri::command]
pub fn save_compressed(state: State<AppState>, id: String, text: String) -> R<String> {
    let s = server_of(&state, &id)?;
    let dir = s.dir().join("pcm-logs");
    std::fs::create_dir_all(&dir).map_err(e)?;
    let name = format!("compact-{}.txt", util::stamp());
    let p = dir.join(name);
    std::fs::write(&p, text).map_err(e)?;
    Ok(p.to_string_lossy().to_string())
}

/// Отправить мод в карантин вручную (из диагностики).
#[tauri::command]
pub async fn quarantine_mod(app: AppHandle, id: String, file: String, reason: String) -> R<()> {
    bg(move || {
        let state = app.state::<AppState>();
        let s = server_of(&state, &id)?;
        mods::set_enabled(&s.dir(), &file, false, "crash", &reason).map_err(e)?;
        journal(&state, &id, "quarantine", format!("В карантин: {file} — {reason}"));
        Ok(())
    })
    .await
}

// ===================================================================== ядра и новые серверы

use pcm_core::catalog::{self, Kind, Plan, Source};
use pcm_core::cores;
use pcm_core::detect::CoreKind;

#[tauri::command]
pub async fn core_versions(core: CoreKind) -> R<Vec<cores::McVersion>> {
    bg(move || cores::mc_versions(core).map_err(e)).await
}

#[tauri::command]
pub async fn core_builds(core: CoreKind, mc: String) -> R<Vec<cores::Build>> {
    bg(move || cores::builds(core, &mc).map_err(e)).await
}

#[derive(Clone, Serialize)]
struct CreateEvent {
    /// id сервера, если это обновление ядра; "new" — мастер нового сервера
    id: String,
    line: Option<String>,
    done: u64,
    total: u64,
}

fn create_emitter(app: &AppHandle, id: &str) -> (impl FnMut(String), impl FnMut(u64, u64)) {
    let (a1, a2) = (app.clone(), app.clone());
    let (i1, i2) = (id.to_string(), id.to_string());
    let mut last = std::time::Instant::now();
    (
        move |line: String| {
            let _ = a1.emit("pcm://create", CreateEvent { id: i1.clone(), line: Some(line), done: 0, total: 0 });
        },
        move |done: u64, total: u64| {
            if last.elapsed() > Duration::from_millis(200) || done == total {
                last = std::time::Instant::now();
                let _ = a2.emit("pcm://create", CreateEvent { id: i2.clone(), line: None, done, total });
            }
        },
    )
}

#[derive(Deserialize)]
pub struct NewServer {
    name: String,
    dir: String,
    core: CoreKind,
    mc: String,
    build: String,
    memory_mb: u32,
    java_path: String,
    accept_eula: bool,
}

#[tauri::command]
pub async fn create_server(app: AppHandle, req: NewServer) -> R<ServerEntry> {
    bg(move || {
        let state = app.state::<AppState>();
        let dir = PathBuf::from(req.dir.trim());
        if dir.as_os_str().is_empty() {
            return Err("не указана папка".into());
        }
        if dir.is_dir() && std::fs::read_dir(&dir).map(|mut d| d.next().is_some()).unwrap_or(false) {
            return Err("папка не пустая — выбери новую или пустую папку".into());
        }
        let java = if req.java_path.trim().is_empty() { "java".to_string() } else { req.java_path.trim().to_string() };
        let (mut log, progress) = create_emitter(&app, "new");
        log(format!("📁 {}", dir.display()));
        let res = cores::install(req.core, &req.mc, &req.build, &dir, &java, &mut log, progress).map_err(e)?;
        cores::write_defaults(&dir, req.core, req.accept_eula, &req.name).map_err(e)?;
        log("✔ Ядро установлено".into());

        let d = detect::detect(&dir);
        let mut s = ServerEntry {
            id: util::short_id(),
            name: if req.name.trim().is_empty() { util::file_name(&dir) } else { req.name.trim().to_string() },
            path: dir.to_string_lossy().to_string(),
            ..Default::default()
        };
        s.backup.password = util::random_password();
        apply_detection(&mut s, &d);
        if s.core == CoreKind::Unknown {
            s.core = req.core;
        }
        if s.mc_version.is_empty() {
            s.mc_version = req.mc.clone();
        }
        if s.loader_version.is_empty() && req.core != CoreKind::Vanilla {
            s.loader_version = res.build.clone();
        }
        s.launch.memory_mb = req.memory_mb.max(1024);
        s.launch.java_path = req.java_path.trim().to_string();
        if let (Some(j), detect::LaunchTarget::None) = (&res.jar, &d.target) {
            s.launch.jar_override = j.clone();
        }
        {
            let mut c = state.config.lock().unwrap();
            c.selected = s.id.clone();
            c.servers.push(s.clone());
        }
        state.save()?;
        Ok(s)
    })
    .await
}

/// Обновить ядро существующего сервера (сервер должен быть остановлен).
#[tauri::command]
pub async fn update_core(app: AppHandle, id: String, build: String) -> R<ServerEntry> {
    bg(move || {
        let state = app.state::<AppState>();
        let _g = BusyGuard::acquire(&state, &id)?;
        if state.pm.is_running(&id) {
            return Err("сначала останови сервер".into());
        }
        let s = server_of(&state, &id)?;
        let (mut log, progress) = create_emitter(&app, &id);
        if backup::find_restic(&state.paths).is_some() {
            log("💾 Снапшот перед обновлением ядра…".into());
            snapshot_with_events(&app, &s, "pre-core-update")?;
        }
        let moved = cores::archive_old_core_jars(&s.dir(), s.core).map_err(e)?;
        for m in &moved {
            log(format!("↪ {} → cores_old", util::file_name(m)));
        }
        let java = if s.launch.java_path.trim().is_empty() { "java".to_string() } else { s.launch.java_path.clone() };
        let res = cores::install(s.core, &s.mc_version, &build, &s.dir(), &java, &mut log, progress).map_err(e)?;
        let mut s2 = s.clone();
        let d = detect::detect(&s2.dir());
        apply_detection(&mut s2, &d);
        s2.loader_version = if d.loader_version.is_empty() { res.build.clone() } else { d.loader_version.clone() };
        if !s2.launch.jar_override.is_empty() {
            s2.launch.jar_override = res.jar.clone().unwrap_or_default();
        }
        {
            let mut c = state.config.lock().unwrap();
            if let Some(x) = c.server_mut(&id) {
                *x = s2.clone();
            }
        }
        state.save()?;
        state.pm.system(&id, format!("⬆ Ядро обновлено: {} {}", s2.core.label(), s2.loader_version));
        journal(&state, &id, "core", format!("Ядро обновлено: {} {} → {}", s.core.label(), s.loader_version, s2.loader_version));
        log("✔ Готово".into());
        Ok(s2)
    })
    .await
}

#[tauri::command]
pub async fn java_check(java: String) -> R<String> {
    bg(move || cores::java_version(if java.trim().is_empty() { "java" } else { java.trim() }).map_err(e)).await
}

// ===================================================================== каталог

fn target(state: &AppState, id: &str, kind: Kind) -> R<catalog::Target> {
    let s = server_of(state, id)?;
    let key = state.config.lock().unwrap().curseforge_key.clone();
    Ok(catalog::Target::for_server(&s, kind, &key))
}

#[tauri::command]
pub async fn catalog_search(app: AppHandle, id: String, kind: Kind, source: Source, query: String, sort: String, offset: u32) -> R<catalog::SearchResult> {
    bg(move || {
        let t = target(&app.state::<AppState>(), &id, kind)?;
        catalog::search(&t, source, &query, &sort, offset).map_err(e)
    })
    .await
}

#[tauri::command]
pub async fn catalog_versions(app: AppHandle, id: String, kind: Kind, source: Source, project: String) -> R<Vec<catalog::FileRef>> {
    bg(move || {
        let t = target(&app.state::<AppState>(), &id, kind)?;
        catalog::versions(&t, source, &project).map_err(e)
    })
    .await
}

#[tauri::command]
pub async fn catalog_plan(app: AppHandle, id: String, kind: Kind, source: Source, project: String, version: Option<String>) -> R<Plan> {
    bg(move || {
        let t = target(&app.state::<AppState>(), &id, kind)?;
        catalog::plan_install(&t, source, &project, version.as_deref()).map_err(e)
    })
    .await
}

#[derive(Clone, Serialize)]
pub struct CatalogEvent {
    pub id: String,
    pub title: String,
    pub done: u64,
    pub total: u64,
}

#[tauri::command]
pub async fn catalog_apply(app: AppHandle, id: String, kind: Kind, plan: Plan) -> R<Vec<String>> {
    bg(move || {
        let state = app.state::<AppState>();
        let t = target(&state, &id, kind)?;
        let mut last = std::time::Instant::now();
        let files = catalog::apply(&t, &plan, |title, done, total| {
            if last.elapsed() > Duration::from_millis(200) || done == total {
                last = std::time::Instant::now();
                let _ = app.emit("pcm://catalog", CatalogEvent { id: id.clone(), title: title.into(), done, total });
            }
        })
        .map_err(e)?;
        for f in &files {
            state.pm.system(&id, format!("⬇ Установлено: {f}"));
        }
        if !files.is_empty() {
            let replaced: Vec<String> = plan.items.iter().filter_map(|i| i.replaces.clone()).collect();
            let kind_s = if matches!(kind, Kind::Mod) { "mods" } else { "plugins" };
            let mut text = format!("Установлено: {}", files.join(", "));
            if !replaced.is_empty() {
                text.push_str(&format!(" (заменены: {})", replaced.join(", ")));
            }
            journal(&state, &id, kind_s, text);
        }
        Ok(files)
    })
    .await
}

#[tauri::command]
pub async fn catalog_updates(app: AppHandle, id: String, kind: Kind) -> R<catalog::UpdatesReport> {
    bg(move || {
        let t = target(&app.state::<AppState>(), &id, kind)?;
        catalog::check_updates(&t).map_err(e)
    })
    .await
}

/// «Скачать подходящую версию» для ошибки «не та версия» / «нет мода».
#[tauri::command]
pub async fn catalog_fix(app: AppHandle, id: String, mod_id: String, range: String) -> R<Plan> {
    bg(move || {
        let state = app.state::<AppState>();
        let s = server_of(&state, &id)?;
        let t = target(&state, &id, Kind::Mod)?;
        // файл, который сейчас стоит под этим id (его заменим)
        let report = mods::list(&s.dir(), s.core.mod_loader(), &s.mods);
        let old = report
            .mods
            .iter()
            .find(|m| m.enabled && m.meta.ids.iter().any(|x| x.eq_ignore_ascii_case(&mod_id)));
        let range = if range.trim().is_empty() { "*".to_string() } else { range };
        catalog::plan_fix_version(&t, &mod_id, &range, old.map(|m| m.file.as_str()), old.map(|m| m.meta.name.as_str())).map_err(e)
    })
    .await
}

fn catalog_key(k: &str) -> String {
    pcm_core::catalog::clean_cf_key(k)
}

#[tauri::command]
pub async fn check_cf_key(key: String) -> R<String> {
    bg(move || pcm_core::catalog::check_cf_key(&key).map_err(e)).await
}

// ===================================================================== открыть папку / файл

/// Открыть папку или файл в проводнике. `reveal` — показать файл выделенным в его папке.
/// Делается на стороне ядра: так не нужен белый список путей у плагина открытия.
#[tauri::command]
pub fn open_path(app: AppHandle, path: String, reveal: bool) -> R<()> {
    use tauri_plugin_opener::OpenerExt;
    let p = PathBuf::from(path.trim());
    // папки mods/plugins могут ещё не существовать — создаём, чтобы было что открыть
    if !reveal && !p.exists() && p.extension().is_none() {
        std::fs::create_dir_all(&p).map_err(e)?;
    }
    if reveal {
        app.opener().reveal_item_in_dir(&p).map_err(e)
    } else {
        app.opener().open_path(p.to_string_lossy(), None::<&str>).map_err(e)
    }
}

// ===================================================================== автоперебор

#[tauri::command]
pub fn bisect_start(app: AppHandle, id: String, settings: pcm_core::bisect::BisectSettings) -> R<()> {
    crate::bisect_run::start(app, id, settings)
}

#[tauri::command]
pub fn bisect_cancel(app: AppHandle, id: String) {
    if let Some(c) = app.state::<crate::bisect_run::BisectState>().running.lock().unwrap().get(&id) {
        c.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

#[derive(Serialize)]
pub struct BisectInfo {
    running: bool,
    last: Option<pcm_core::bisect::Report>,
    test_id: String,
}

#[tauri::command]
pub fn bisect_info(app: AppHandle, id: String) -> BisectInfo {
    let bs = app.state::<crate::bisect_run::BisectState>();
    let running = bs.running.lock().unwrap().contains_key(&id);
    let last = bs.last.lock().unwrap().get(&id).cloned();
    BisectInfo { running, last, test_id: crate::bisect_run::test_id(&id) }
}

// ===================================================================== советы

#[tauri::command]
pub async fn get_advice(app: AppHandle, id: String) -> R<Vec<pcm_core::advice::Advice>> {
    bg(move || {
        let state = app.state::<AppState>();
        let s = server_of(&state, &id)?;
        let dir = s.dir();
        let report = s.core.supports_mods().then(|| mods::list(&dir, s.core.mod_loader(), &s.mods));
        let plugin_names: Vec<String> = if s.core.supports_plugins() {
            plugins::list(&dir).plugins.into_iter().filter(|p| p.enabled).map(|p| p.name).collect()
        } else {
            vec![]
        };
        let java = if s.launch.java_path.trim().is_empty() { "java".to_string() } else { s.launch.java_path.clone() };
        let java_major = cores::java_version(&java).ok().and_then(|v| pcm_core::advice::java_major(&v));
        let lag = std::fs::read_to_string(dir.join("logs/latest.log"))
            .map(|t| t.lines().filter(|l| l.contains("Can't keep up!")).count())
            .unwrap_or(0);
        let sys_mb = state.pm.metrics(&id).system_ram_total / 1024 / 1024;
        Ok(pcm_core::advice::advise(&pcm_core::advice::Input {
            server: &s,
            mods: report.as_ref(),
            plugin_names,
            props: props::read(&dir),
            system_ram_mb: sys_mb,
            java_major,
            lag_warnings: lag,
        }))
    })
    .await
}

// ===================================================================== сеть

#[tauri::command]
pub fn net_report(app: AppHandle) -> crate::netmon::NetReport {
    crate::netmon::report(&app)
}

fn server_port(state: &AppState, id: &str) -> R<u16> {
    let s = server_of(state, id)?;
    Ok(props::read(&s.dir())
        .iter()
        .find(|(k, _)| k == "server-port")
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(25565))
}

#[tauri::command]
pub async fn connect_info(app: AppHandle, id: String, check: bool) -> R<pcm_core::network::ConnectInfo> {
    bg(move || {
        let state = app.state::<AppState>();
        let port = server_port(&state, &id)?;
        // проверка снаружи имеет смысл, только когда сервер слушает порт
        let check = check && state.pm.status(&id).status == pcm_core::process::Status::Running;
        Ok(pcm_core::network::connect_info(port, check))
    })
    .await
}

#[tauri::command]
pub async fn upnp_open(app: AppHandle, id: String) -> R<u16> {
    bg(move || {
        let port = server_port(&app.state::<AppState>(), &id)?;
        pcm_core::network::upnp_open(port).map_err(e)?;
        Ok(port)
    })
    .await
}

#[tauri::command]
pub async fn upnp_close(app: AppHandle, id: String) -> R<()> {
    bg(move || {
        let port = server_port(&app.state::<AppState>(), &id)?;
        pcm_core::network::upnp_close(port).map_err(e)
    })
    .await
}

// ===================================================================== сборки

#[tauri::command]
pub async fn modpack_inspect(path: String) -> R<pcm_core::modpack::PackInfo> {
    bg(move || pcm_core::modpack::inspect(&PathBuf::from(path)).map_err(e)).await
}

#[derive(Deserialize)]
pub struct ImportReq {
    pack: String,
    name: String,
    dir: String,
    memory_mb: u32,
    java_path: String,
    accept_eula: bool,
}

#[derive(Serialize)]
pub struct ImportOut {
    server: ServerEntry,
    result: pcm_core::modpack::ImportResult,
}

/// Новый сервер из сборки: ядро нужной версии + файлы сборки.
#[tauri::command]
pub async fn modpack_import(app: AppHandle, req: ImportReq) -> R<ImportOut> {
    bg(move || {
        use pcm_core::modpack;
        let state = app.state::<AppState>();
        let pack = PathBuf::from(&req.pack);
        let info = modpack::inspect(&pack).map_err(e)?;
        let dir = PathBuf::from(req.dir.trim());
        if dir.is_dir() && std::fs::read_dir(&dir).map(|mut d| d.next().is_some()).unwrap_or(false) {
            return Err("папка не пустая — выбери новую или пустую папку".into());
        }
        let java = if req.java_path.trim().is_empty() { "java".to_string() } else { req.java_path.trim().to_string() };
        let cf_key = state.config.lock().unwrap().curseforge_key.clone();
        let (mut log, mut progress) = create_emitter(&app, "new");
        log(format!("📦 {} {} — {} {} · Minecraft {}", info.name, info.version, info.core.label(), info.loader_version, info.mc));
        let core_res = cores::install(info.core, &info.mc, &info.loader_version, &dir, &java, &mut log, &mut progress).map_err(e)?;
        log("⬇ Файлы сборки…".into());
        let result = modpack::import_files(&pack, &dir, &cf_key, |i, n, name| {
            progress(i as u64, n as u64);
            if i % 10 == 0 || i == n {
                log(format!("  {i}/{n} {name}"));
            }
        })
        .map_err(e)?;
        log(format!(
            "✔ Скачано {}, пропущено клиентских {}, файлов настроек {}{}",
            result.downloaded,
            result.skipped_client,
            result.overrides,
            if result.manual.is_empty() { String::new() } else { format!(", вручную: {}", result.manual.len()) }
        ));
        cores::write_defaults(&dir, info.core, req.accept_eula, &info.name).map_err(e)?;

        let d = detect::detect(&dir);
        let mut s = ServerEntry {
            id: util::short_id(),
            name: if req.name.trim().is_empty() { info.name.clone() } else { req.name.trim().to_string() },
            path: dir.to_string_lossy().to_string(),
            ..Default::default()
        };
        s.backup.password = util::random_password();
        apply_detection(&mut s, &d);
        if s.core == CoreKind::Unknown {
            s.core = info.core;
        }
        if s.mc_version.is_empty() {
            s.mc_version = info.mc.clone();
        }
        if s.loader_version.is_empty() {
            s.loader_version = core_res.build.clone();
        }
        s.launch.memory_mb = req.memory_mb.max(2048);
        s.launch.java_path = req.java_path.trim().to_string();
        if let (Some(j), detect::LaunchTarget::None) = (&core_res.jar, &d.target) {
            s.launch.jar_override = j.clone();
        }
        {
            let mut c = state.config.lock().unwrap();
            c.selected = s.id.clone();
            c.servers.push(s.clone());
        }
        state.save()?;
        Ok(ImportOut { server: s, result })
    })
    .await
}

/// Версия NeoForge/Forge для клиентской сборки: у гибридов (Youer) её нет в имени ядра.
fn loader_version_for_pack(s: &ServerEntry) -> String {
    match s.core {
        CoreKind::NeoForge | CoreKind::Forge | CoreKind::Fabric | CoreKind::Quilt => s.loader_version.clone(),
        _ => {
            let neo = s.dir().join("libraries/net/neoforged/neoforge");
            let mut v: Vec<String> = std::fs::read_dir(&neo)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.file_name().to_string_lossy().to_string())
                .collect();
            v.sort_by(|a, b| detect::version_cmp(a, b));
            v.pop().or_else(|| {
                let core = if s.core == CoreKind::Mohist { CoreKind::Forge } else { CoreKind::NeoForge };
                cores::builds(core, &s.mc_version).ok().and_then(|b| b.iter().find(|x| x.stable).map(|x| x.id.clone()))
            })
            .unwrap_or_default()
        }
    }
}

#[tauri::command]
pub async fn modpack_export(app: AppHandle, id: String, path: String, include_config: bool) -> R<pcm_core::modpack::ExportResult> {
    bg(move || {
        let state = app.state::<AppState>();
        let s = server_of(&state, &id)?;
        let core = match s.core {
            CoreKind::Youer | CoreKind::Arclight => CoreKind::NeoForge,
            CoreKind::Mohist => CoreKind::Forge,
            c => c,
        };
        let opt = pcm_core::modpack::ExportOptions {
            name: s.name.clone(),
            version: chrono::Local::now().format("%Y.%m.%d").to_string(),
            mc: s.mc_version.clone(),
            core,
            loader_version: loader_version_for_pack(&s),
            include_config,
        };
        pcm_core::modpack::export_client(&s.dir(), &s.mods, &opt, &PathBuf::from(path)).map_err(e)
    })
    .await
}

// ===================================================================== игроки и уведомления

#[derive(Serialize)]
pub struct PlayerRow {
    name: String,
    online: bool,
    #[serde(flatten)]
    rec: pcm_core::players::PlayerRec,
    op: bool,
    whitelisted: bool,
    banned: bool,
}

#[derive(Serialize)]
pub struct PlayersInfo {
    running: bool,
    rows: Vec<PlayerRow>,
    lists: pcm_core::players::ServerLists,
    shared_ips: Vec<(String, Vec<String>)>,
    chat: Vec<pcm_core::players::ChatLine>,
    audit: Vec<pcm_core::players::AuditLine>,
    requests: Vec<pcm_core::players::WlRequest>,
    tempbans: std::collections::BTreeMap<String, pcm_core::players::TempBan>,
    /// онлайн за последние 7 дней (время, игроков)
    samples: Vec<(i64, u16)>,
}

#[tauri::command]
pub async fn players_info(app: AppHandle, id: String) -> R<PlayersInfo> {
    bg(move || {
        let state = app.state::<AppState>();
        let s = server_of(&state, &id)?;
        let st = state.pm.status(&id);
        let lists = pcm_core::players::lists(&s.dir());
        let week = chrono::Utc::now().timestamp() - 7 * 86_400;
        let (players, shared, chat, audit, requests, tempbans, samples) = crate::social::with_db(&app, &id, |db| {
            (
                db.players.clone(),
                db.shared_ips(),
                db.chat.iter().rev().take(200).cloned().collect::<Vec<_>>(),
                db.audit.iter().rev().take(100).cloned().collect::<Vec<_>>(),
                db.requests.iter().rev().cloned().collect::<Vec<_>>(),
                db.tempbans.clone(),
                db.samples.iter().filter(|(t, _)| *t >= week).cloned().collect::<Vec<_>>(),
            )
        });
        let lower = |v: &[String]| v.iter().map(|x| x.to_lowercase()).collect::<std::collections::HashSet<_>>();
        let ops = lower(&lists.ops);
        let wl = lower(&lists.whitelist);
        let bans: std::collections::HashSet<String> = lists.banned.iter().map(|x| x.0.to_lowercase()).collect();
        let mut names: std::collections::BTreeSet<String> = players.keys().cloned().collect();
        names.extend(lists.known.keys().cloned());
        names.extend(st.players.iter().cloned());
        let mut rows: Vec<PlayerRow> = names
            .into_iter()
            .map(|n| {
                let l = n.to_lowercase();
                PlayerRow {
                    online: st.players.iter().any(|p| p.eq_ignore_ascii_case(&n)),
                    rec: players.get(&n).cloned().unwrap_or_default(),
                    op: ops.contains(&l),
                    whitelisted: wl.contains(&l),
                    banned: bans.contains(&l),
                    name: n,
                }
            })
            .collect();
        rows.sort_by(|a, b| b.online.cmp(&a.online).then(b.rec.last_seen.cmp(&a.rec.last_seen)).then(a.name.cmp(&b.name)));
        Ok(PlayersInfo {
            running: st.status == pcm_core::process::Status::Running,
            rows,
            lists,
            shared_ips: shared,
            chat,
            audit,
            requests,
            tempbans,
            samples,
        })
    })
    .await
}

/// Действие с игроком: команда серверу. Имя и аргументы проверяются, чтобы нельзя было подставить лишнее.
/// `minutes` — для временного бана.
fn do_player_action(app: &AppHandle, id: &str, action: &str, name: &str, arg: &str, minutes: u32) -> R<String> {
    let state = app.state::<AppState>();
    let mut arg = arg.to_string();
    if action == "tempban" {
        let mins = minutes.clamp(1, 60 * 24 * 365);
        let until = chrono::Local::now() + chrono::Duration::minutes(mins as i64);
        let when = until.format("%d.%m %H:%M").to_string();
        let reason = arg.trim().to_string();
        arg = if reason.is_empty() { format!("Временный бан до {when}") } else { format!("{reason} (до {when})") };
        crate::social::with_db(app, id, |db| {
            db.tempbans.insert(name.to_string(), pcm_core::players::TempBan { until: until.timestamp(), reason });
        });
        crate::social::mark_dirty(app, id);
    }
    let cmd = pcm_core::players::action_command(action, name, &arg)?;
    if action == "pardon" {
        crate::social::with_db(app, id, |db| db.tempbans.remove(name));
        crate::social::mark_dirty(app, id);
    }
    if action == "whitelist_add" {
        crate::social::with_db(app, id, |db| db.drop_request(name));
        crate::social::mark_dirty(app, id);
    }
    state.pm.system(id, format!("> {cmd}"));
    crate::social::audit(app, id, &cmd, "console");
    state.pm.send(id, &cmd).map_err(e)?;
    Ok(cmd)
}

#[tauri::command]
pub fn player_action(app: AppHandle, id: String, action: String, name: String, reason: String, minutes: Option<u32>) -> R<()> {
    do_player_action(&app, &id, &action, &name, &reason, minutes.unwrap_or(60)).map(|_| ())
}

#[derive(Serialize)]
pub struct BulkResult {
    ok: usize,
    errors: Vec<String>,
}

/// То же действие (или своя кнопка, `action = "custom:<номер>"`) для нескольких игроков.
#[tauri::command]
pub fn players_bulk(app: AppHandle, id: String, action: String, names: Vec<String>, arg: String, minutes: Option<u32>) -> R<BulkResult> {
    let state = app.state::<AppState>();
    let s = server_of(&state, &id)?;
    let mut r = BulkResult { ok: 0, errors: vec![] };
    for n in names.iter().take(200) {
        let res = if let Some(i) = action.strip_prefix("custom:") {
            let b = i.parse::<usize>().ok().and_then(|i| s.player_buttons.get(i)).ok_or("кнопка не найдена")?;
            pcm_core::players::custom_command(&b.command, n).and_then(|cmd| {
                state.pm.system(&id, format!("> {cmd}"));
                crate::social::audit(&app, &id, &cmd, "console");
                state.pm.send(&id, &cmd).map_err(|x| x.to_string())
            })
        } else {
            do_player_action(&app, &id, &action, n, &arg, minutes.unwrap_or(60)).map(|_| ())
        };
        match res {
            Ok(()) => r.ok += 1,
            Err(x) => r.errors.push(format!("{n}: {x}")),
        }
    }
    Ok(r)
}

#[derive(Serialize)]
pub struct PlayerCard {
    name: String,
    online: bool,
    rec: pcm_core::players::PlayerRec,
    note: String,
    tempban: Option<pcm_core::players::TempBan>,
    /// другие ники с теми же IP
    alts: Vec<String>,
    chat: Vec<pcm_core::players::ChatLine>,
    audit: Vec<pcm_core::players::AuditLine>,
    reports: Vec<pcm_core::reports::Report>,
    live: Option<pcm_core::players::Live>,
    uuid: String,
}

/// Карточка игрока: история, заметка, его репорты, а если он онлайн — здоровье, место, инвентарь.
#[tauri::command]
pub async fn player_card(app: AppHandle, id: String, name: String) -> R<PlayerCard> {
    bg(move || {
        if !pcm_core::players::valid_name(&name) {
            return Err("недопустимое имя игрока".into());
        }
        let state = app.state::<AppState>();
        let s = server_of(&state, &id)?;
        let online = state.pm.status(&id).players.iter().any(|p| p.eq_ignore_ascii_case(&name));
        let low = name.to_lowercase();
        let (rec, note, tempban, alts, chat, audit) = crate::social::with_db(&app, &id, |db| {
            let rec = db.players.iter().find(|(k, _)| k.eq_ignore_ascii_case(&name)).map(|(_, v)| v.clone()).unwrap_or_default();
            let alts: Vec<String> = db
                .shared_ips()
                .into_iter()
                .filter(|(_, ns)| ns.iter().any(|n| n.eq_ignore_ascii_case(&name)))
                .flat_map(|(_, ns)| ns)
                .filter(|n| !n.eq_ignore_ascii_case(&name))
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect();
            (
                rec,
                db.notes.get(&low).cloned().unwrap_or_default(),
                db.tempbans.iter().find(|(k, _)| k.eq_ignore_ascii_case(&name)).map(|(_, v)| v.clone()),
                alts,
                db.chat.iter().rev().filter(|c| c.name.eq_ignore_ascii_case(&name)).take(60).cloned().collect::<Vec<_>>(),
                db.audit.iter().rev().filter(|a| a.cmd.to_lowercase().split_whitespace().any(|w| w == low)).take(40).cloned().collect::<Vec<_>>(),
            )
        });
        let reports = pcm_core::reports::list(&s.dir()).into_iter().filter(|r| r.player.eq_ignore_ascii_case(&name)).collect();
        let live = if online {
            state
                .pm
                .query(&id, &format!("data get entity {name}"), r"has the following entity data|No entity was found", Duration::from_millis(2500))
                .ok()
                .and_then(|lines| lines.into_iter().find(|l| l.contains("has the following entity data")))
                .map(|l| pcm_core::players::parse_entity(&l))
        } else {
            None
        };
        let uuid = pcm_core::players::lists(&s.dir()).known.iter().find(|(k, _)| k.eq_ignore_ascii_case(&name)).map(|(_, v)| v.clone()).unwrap_or_default();
        Ok(PlayerCard { name, online, rec, note, tempban, alts, chat, audit, reports, live, uuid })
    })
    .await
}

#[tauri::command]
pub fn player_note(app: AppHandle, id: String, name: String, text: String) -> R<()> {
    if !pcm_core::players::valid_name(&name) {
        return Err("недопустимое имя игрока".into());
    }
    let text: String = text.chars().take(2000).collect();
    crate::social::with_db(&app, &id, |db| {
        if text.trim().is_empty() {
            db.notes.remove(&name.to_lowercase());
        } else {
            db.notes.insert(name.to_lowercase(), text);
        }
    });
    crate::social::mark_dirty(&app, &id);
    Ok(())
}

/// Отклонить заявку на вход (убрать из списка).
#[tauri::command]
pub fn player_request_drop(app: AppHandle, id: String, name: String) {
    crate::social::with_db(&app, &id, |db| db.drop_request(&name));
    crate::social::mark_dirty(&app, &id);
}

/// Проверка уведомлений: тестовое сообщение во все каналы; для Telegram — ещё и имя бота.
#[tauri::command]
pub async fn notify_test(settings: pcm_core::notify::NotifySettings) -> R<String> {
    bg(move || {
        if !settings.any() {
            return Err("не настроен ни Telegram, ни Discord".into());
        }
        let mut ok = Vec::new();
        if settings.telegram_ready() {
            let bot = pcm_core::notify::telegram_me(&settings.telegram_token).map_err(e)?;
            ok.push(format!("Telegram (@{bot})"));
        }
        let errs = pcm_core::notify::send(&settings, "✅ ProtoCore-MCS-Manager: тестовое уведомление. Всё работает.");
        if !errs.is_empty() {
            return Err(errs.join("; "));
        }
        if settings.discord_ready() {
            ok.push("Discord".into());
        }
        Ok(ok.join(", "))
    })
    .await
}

// ===================================================================== снапшоты: просмотр, точечное восстановление, сравнение, копия

fn find_snapshot(repo: &Repo, snap: &str) -> R<Snapshot> {
    repo.snapshots()
        .map_err(e)?
        .into_iter()
        .find(|x| x.id == snap || x.short_id == snap)
        .ok_or_else(|| "снапшот не найден".to_string())
}

#[derive(Serialize)]
pub struct LsOut {
    entries: Vec<backup::Entry>,
    /// uuid → имя игрока (для папки playerdata)
    names: HashMap<String, String>,
}

#[tauri::command]
pub async fn snapshot_ls(app: AppHandle, id: String, snapshot: String, rel: String) -> R<LsOut> {
    bg(move || {
        let state = app.state::<AppState>();
        let s = server_of(&state, &id)?;
        let repo = Repo::for_server(&state.paths, &s).map_err(e)?;
        let snap = find_snapshot(&repo, &snapshot)?;
        let entries = repo.ls(&snap, &rel).map_err(e)?;
        let names = pcm_core::players::lists(&s.dir()).known.into_iter().map(|(n, u)| (u, n)).collect();
        Ok(LsOut { entries, names })
    })
    .await
}

/// Вернуть файл или папку из снапшота: на место (сервер должен быть остановлен,
/// перед этим делается снапшот текущего состояния) или рядом, в папку restored/.
#[tauri::command]
pub async fn snapshot_restore(app: AppHandle, id: String, snapshot: String, rel: String, in_place: bool) -> R<String> {
    bg(move || {
        let state = app.state::<AppState>();
        let _g = BusyGuard::acquire(&state, &id)?;
        let s = server_of(&state, &id)?;
        let repo = Repo::for_server(&state.paths, &s).map_err(e)?;
        let snap = find_snapshot(&repo, &snapshot)?;
        let rel = rel.trim_matches('/').to_string();
        let dest = if in_place {
            if state.pm.is_running(&id) {
                return Err("останови сервер: на работающем сервере он перезапишет восстановленные файлы".into());
            }
            snapshot_with_events(&app, &s, "pre-restore")?;
            s.dir().join(&rel)
        } else {
            s.dir().join("restored").join(&snap.short_id).join(&rel)
        };
        repo.restore_item(&snap, &rel, &dest).map_err(e)?;
        let where_ = if in_place { "на место".to_string() } else { format!("в restored/{}", snap.short_id) };
        state.pm.system(&id, format!("⏪ Восстановлено из {}: {rel} ({where_})", snap.short_id));
        journal(&state, &id, "backup", format!("Восстановлено из снапшота {}: {rel} ({where_})", snap.short_id));
        Ok(dest.to_string_lossy().to_string())
    })
    .await
}

#[tauri::command]
pub async fn snapshot_diff(app: AppHandle, id: String, a: String, b: String) -> R<backup::Diff> {
    bg(move || {
        let state = app.state::<AppState>();
        let s = server_of(&state, &id)?;
        let repo = Repo::for_server(&state.paths, &s).map_err(e)?;
        let (sa, sb) = (find_snapshot(&repo, &a)?, find_snapshot(&repo, &b)?);
        repo.diff(&sa, &sb).map_err(e)
    })
    .await
}

pub fn copy_blocking(app: &AppHandle, id: &str) -> R<()> {
    let state = app.state::<AppState>();
    let s = server_of(&state, id)?;
    if s.backup.copy_repo.trim().is_empty() {
        return Err("второе хранилище не настроено".into());
    }
    let repo = Repo::for_server(&state.paths, &s).map_err(e)?;
    state.pm.system(id, "📤 Копия снапшотов во второе хранилище…");
    match repo.copy_to(s.backup.copy_repo.trim(), &s.backup.copy_env, s.backup.keep_last) {
        Ok(_) => {
            state.pm.system(id, "📤 Копия готова");
            Ok(())
        }
        Err(err) => {
            state.pm.system(id, format!("✖ Копия не удалась: {err}"));
            if state.config.lock().unwrap().notify.on_backup_fail {
                crate::social::notify(app, &format!("copy:{id}"), Duration::from_secs(3600), format!("⚠ Копия снапшотов «{}» во второе хранилище не удалась: {err}", s.name));
            }
            Err(err.to_string())
        }
    }
}

#[tauri::command]
pub async fn copy_now(app: AppHandle, id: String) -> R<()> {
    bg(move || {
        let state = app.state::<AppState>();
        let _g = BusyGuard::acquire(&state, &id)?;
        drop(_g);
        copy_blocking(&app, &id)
    })
    .await
}

#[tauri::command]
pub async fn verify_repo(app: AppHandle, id: String) -> R<String> {
    bg(move || {
        let state = app.state::<AppState>();
        let s = server_of(&state, &id)?;
        let out = Repo::for_server(&state.paths, &s).map_err(e)?.check_data(5).map_err(e)?;
        journal(&state, &id, "backup", "Проверка снапшотов (5% данных): ошибок нет");
        Ok(out)
    })
    .await
}

#[tauri::command]
pub fn get_changes(state: State<AppState>, id: String) -> Vec<pcm_core::changes::Change> {
    pcm_core::changes::recent(&state.paths.data, &id, 300)
}

// ===================================================================== Java, проверка перед запуском, логи, песочница

#[tauri::command]
pub async fn java_list() -> R<Vec<pcm_core::java::JavaInstall>> {
    bg(|| Ok(pcm_core::java::scan())).await
}

#[derive(Clone, Serialize)]
struct JavaEvent {
    major: u32,
    done: u64,
    total: u64,
}

#[tauri::command]
pub async fn java_download(app: AppHandle, major: u32) -> R<pcm_core::java::JavaInstall> {
    bg(move || {
        let mut last = std::time::Instant::now();
        pcm_core::java::download_temurin(major, |done, total| {
            if last.elapsed() > Duration::from_millis(250) || done == total {
                last = std::time::Instant::now();
                let _ = app.emit("pcm://java", JavaEvent { major, done, total });
            }
        })
        .map_err(e)
    })
    .await
}

#[derive(Serialize)]
pub struct JavaNeed {
    required: Option<u32>,
    mc_version: String,
}

#[tauri::command]
pub fn java_required(state: State<AppState>, id: String) -> R<JavaNeed> {
    let s = server_of(&state, &id)?;
    let mc = if s.mc_version.is_empty() { detect::detect(&s.dir()).mc_version } else { s.mc_version.clone() };
    Ok(JavaNeed { required: pcm_core::java::required_for(&mc), mc_version: mc })
}

#[tauri::command]
pub async fn preflight(app: AppHandle, id: String) -> R<Vec<pcm_core::preflight::Check>> {
    bg(move || {
        let state = app.state::<AppState>();
        let s = server_of(&state, &id)?;
        Ok(pcm_core::preflight::run(&s, state.pm.is_running(&id)))
    })
    .await
}

#[tauri::command]
pub async fn logs_info(app: AppHandle, id: String) -> R<pcm_core::logs::LogsInfo> {
    bg(move || {
        let state = app.state::<AppState>();
        Ok(pcm_core::logs::list(&server_of(&state, &id)?.dir()))
    })
    .await
}

#[tauri::command]
pub async fn logs_search(app: AppHandle, id: String, query: String) -> R<Vec<pcm_core::logs::Hit>> {
    bg(move || {
        let state = app.state::<AppState>();
        Ok(pcm_core::logs::search(&server_of(&state, &id)?.dir(), &query, 500))
    })
    .await
}

#[tauri::command]
pub async fn logs_clean(app: AppHandle, id: String, days: u32) -> R<pcm_core::logs::CleanResult> {
    bg(move || {
        let state = app.state::<AppState>();
        pcm_core::logs::clean(&server_of(&state, &id)?.dir(), days).map_err(e)
    })
    .await
}

#[tauri::command]
pub async fn sandbox_update(app: AppHandle, id: String, plan: Plan) -> R<crate::bisect_run::SandboxResult> {
    bg(move || {
        let state = app.state::<AppState>();
        let t = target(&state, &id, Kind::Mod)?;
        let r = crate::bisect_run::sandbox_update(&app, &id, &plan, t)?;
        if r.ok {
            let replaced: Vec<String> = plan.items.iter().filter_map(|i| i.replaces.clone()).collect();
            journal(&state, &id, "mods", format!("Обновлено после проверки в копии: {} (заменены: {})", r.installed.join(", "), replaced.join(", ")));
            state.pm.system(&id, format!("✔ Обновления проверены в копии и установлены: {}", r.installed.len()));
        } else {
            state.pm.system(&id, format!("✖ Проверка обновлений: {}", r.message));
        }
        Ok(r)
    })
    .await
}

#[tauri::command]
pub fn set_simple_mode(state: State<AppState>, on: bool) -> R<()> {
    state.config.lock().unwrap().simple_mode = on;
    state.save()
}

#[derive(Serialize)]
pub struct FoundChat {
    id: String,
    name: String,
}

#[tauri::command]
pub async fn telegram_find_chat(token: String) -> R<FoundChat> {
    bg(move || match pcm_core::notify::telegram_find_chat(token.trim()).map_err(e)? {
        Some((id, name)) => Ok(FoundChat { id, name }),
        None => Err("бот пока не получил сообщений: открой его в Telegram, нажми «Start» (или напиши любое сообщение) и нажми кнопку ещё раз".into()),
    })
    .await
}

#[tauri::command]
pub fn set_hash_ips(state: State<AppState>, on: bool) -> R<()> {
    state.config.lock().unwrap().hash_player_ips = on;
    state.save()
}

// ===================================================================== файлы настроек и звук

fn en(state: &AppState) -> bool {
    state.config.lock().unwrap().language == "en"
}

#[tauri::command]
pub async fn cfg_list(app: AppHandle, id: String) -> R<Vec<pcm_core::cfgfiles::CfgFile>> {
    bg(move || {
        let state = app.state::<AppState>();
        Ok(pcm_core::cfgfiles::discover(&server_of(&state, &id)?.dir()))
    })
    .await
}

#[tauri::command]
pub async fn cfg_load(app: AppHandle, id: String, rel: String) -> R<pcm_core::cfgfiles::Loaded> {
    bg(move || {
        let state = app.state::<AppState>();
        pcm_core::cfgfiles::load(&server_of(&state, &id)?.dir(), &rel, en(&state)).map_err(e)
    })
    .await
}

#[tauri::command]
pub async fn cfg_save(app: AppHandle, id: String, rel: String, changes: Vec<pcm_core::cfgfiles::Change>) -> R<pcm_core::cfgfiles::Loaded> {
    bg(move || {
        let state = app.state::<AppState>();
        let dir = server_of(&state, &id)?.dir();
        let before = pcm_core::cfgfiles::load(&dir, &rel, false).map_err(e)?;
        pcm_core::cfgfiles::save_changes(&dir, &rel, &changes).map_err(e)?;
        let diff: Vec<String> = changes
            .iter()
            .map(|c| {
                let old = before.entries.iter().find(|x| x.path == c.path).map(|x| x.value.clone()).unwrap_or_default();
                format!("{}: {old} → {}", c.path, c.value)
            })
            .collect();
        journal(&state, &id, "settings", format!("{rel}: {}", diff.join("; ")));
        pcm_core::cfgfiles::load(&dir, &rel, en(&state)).map_err(e)
    })
    .await
}

#[tauri::command]
pub async fn cfg_save_text(app: AppHandle, id: String, rel: String, text: String) -> R<pcm_core::cfgfiles::Loaded> {
    bg(move || {
        let state = app.state::<AppState>();
        let dir = server_of(&state, &id)?.dir();
        pcm_core::cfgfiles::save_text(&dir, &rel, &text).map_err(e)?;
        journal(&state, &id, "settings", format!("{rel}: изменён вручную (режим «Текст»)"));
        pcm_core::cfgfiles::load(&dir, &rel, en(&state)).map_err(e)
    })
    .await
}

#[tauri::command]
pub fn save_sounds(state: State<AppState>, sounds: pcm_core::sound::SoundSettings) -> R<()> {
    state.config.lock().unwrap().sounds = sounds;
    state.save()
}

#[tauri::command]
pub fn sound_test(state: State<AppState>, kind: pcm_core::sound::Sound, volume: u32) {
    let mut s = state.config.lock().unwrap().sounds.clone();
    s.volume = volume;
    pcm_core::sound::play(kind, &s, &state.paths.branding, true);
}

// ===================================================================== иконки серверов, пресеты темы

#[tauri::command]
pub async fn server_icons(app: AppHandle) -> R<HashMap<String, String>> {
    bg(move || {
        let servers = app.state::<AppState>().config.lock().unwrap().servers.clone();
        Ok(servers.iter().filter_map(|s| pcm_core::util::server_icon(&s.dir()).map(|i| (s.id.clone(), i))).collect())
    })
    .await
}

#[tauri::command]
pub async fn set_server_icon(app: AppHandle, id: String, path: String) -> R<Option<String>> {
    bg(move || {
        let state = app.state::<AppState>();
        let dir = server_of(&state, &id)?.dir();
        pcm_core::util::set_server_icon(&dir, std::path::Path::new(&path)).map_err(e)?;
        journal(&state, &id, "settings", "Новая иконка сервера (server-icon.png)");
        Ok(pcm_core::util::server_icon(&dir))
    })
    .await
}

#[tauri::command]
pub async fn remove_server_icon(app: AppHandle, id: String) -> R<Option<String>> {
    bg(move || {
        let state = app.state::<AppState>();
        let dir = server_of(&state, &id)?.dir();
        pcm_core::util::remove_server_icon(&dir).map_err(e)?;
        Ok(pcm_core::util::server_icon(&dir))
    })
    .await
}

#[tauri::command]
pub fn save_theme_presets(state: State<AppState>, presets: Vec<pcm_core::config::ThemePreset>) -> R<()> {
    state.config.lock().unwrap().theme_presets = presets.into_iter().take(50).collect();
    state.save()
}

// ===================================================================== баг-трекер

#[derive(Serialize)]
pub struct ReportInfo {
    kind: Option<pcm_core::reports::Kind>,
    unsupported: String,
    embedded: bool,
    installed: bool,
    /// Какая сборка мода выбрана («NeoForge 1.21.1»), пусто для плагина
    build: String,
    /// false — точной сборки нет, ставится ближайшая
    exact: bool,
    /// Мод откатывали на этой версии — можно попробовать снова
    can_retry: bool,
    /// Мод/плагин написал в лог, что загрузился (сервер запущен)
    active: bool,
    settings: pcm_core::reports::ReportSettings,
    reports: Vec<pcm_core::reports::Report>,
    restart_needed: bool,
}

fn report_info_for(app: &AppHandle, s: &pcm_core::config::ServerEntry, restart_needed: bool) -> ReportInfo {
    let choice = pcm_core::reports::choose(s);
    let (kind, unsupported) = match &choice {
        Ok(c) => (Some(c.kind), String::new()),
        Err(e) => (None, e.clone()),
    };
    let build = match &choice {
        Ok(pcm_core::reports::Choice { build: Some(b), .. }) => {
            let l = match b.loader {
                pcm_core::detect::ModLoader::Forge => "Forge",
                pcm_core::detect::ModLoader::NeoForge => "NeoForge",
                _ => "Fabric",
            };
            format!("{l} {}", b.label)
        }
        _ => String::new(),
    };
    ReportInfo {
        kind,
        unsupported,
        embedded: choice.as_ref().map(|c| !pcm_core::reports::embedded_choice(c).is_empty()).unwrap_or(false),
        installed: kind.map(|k| pcm_core::reports::installed(&s.dir(), k)).unwrap_or(false),
        build,
        exact: choice.as_ref().map(|c| c.exact).unwrap_or(true),
        can_retry: s.report.incompatible.iter().any(|v| v == s.mc_version.trim()),
        active: app.state::<crate::social::Social>().report_active.lock().unwrap().contains(&s.id),
        settings: s.report.clone(),
        reports: pcm_core::reports::list(&s.dir()),
        restart_needed,
    }
}

#[tauri::command]
pub async fn report_info(app: AppHandle, id: String) -> R<ReportInfo> {
    bg(move || {
        let state = app.state::<AppState>();
        let s = server_of(&state, &id)?;
        Ok(report_info_for(&app, &s, false))
    })
    .await
}

/// Сохранить настройки баг-трекера: поставить/убрать jar, обновить reports/settings.json
/// (плагин и мод перечитывают его на лету — кулдаун и права меняются без перезапуска).
#[tauri::command]
pub async fn report_save(app: AppHandle, id: String, settings: pcm_core::reports::ReportSettings) -> R<ReportInfo> {
    bg(move || {
        let state = app.state::<AppState>();
        let mut settings = settings;
        settings.cooldown_sec = settings.cooldown();
        let s = {
            let mut c = state.config.lock().unwrap();
            let srv = c.server_mut(&id).ok_or("сервер не найден")?;
            // список откатов ведёт менеджер (сбрасывается только кнопкой «Попробовать снова»)
            settings.incompatible = srv.report.incompatible.clone();
            srv.report = settings.clone();
            srv.clone()
        };
        state.save()?;
        let lang = state.config.lock().unwrap().language.clone();
        let mut restart = false;
        let area = |k| if k == pcm_core::reports::Kind::Plugin { "plugins" } else { "mods" };
        if let Ok(choice) = pcm_core::reports::choose(&s) {
            let dir = s.dir();
            if settings.enabled {
                let changed = pcm_core::reports::install(&dir, &choice).map_err(e)?;
                pcm_core::reports::write_settings(&s, &lang).map_err(e)?;
                restart = changed && state.pm.is_running(&id);
                if changed {
                    journal(&state, &id, area(choice.kind), "Включён баг-трекер (/report)");
                }
            } else if pcm_core::reports::installed(&dir, choice.kind) {
                pcm_core::reports::uninstall(&dir, choice.kind).map_err(e)?;
                app.state::<crate::social::Social>().report_active.lock().unwrap().remove(&id);
                restart = state.pm.is_running(&id);
                journal(&state, &id, area(choice.kind), "Выключен баг-трекер");
            }
        }
        Ok(report_info_for(&app, &s, restart))
    })
    .await
}

/// «Попробовать снова»: забыть, что мод откатывали на этой версии.
#[tauri::command]
pub async fn report_retry(app: AppHandle, id: String) -> R<ReportInfo> {
    bg(move || {
        let state = app.state::<AppState>();
        let s = {
            let mut c = state.config.lock().unwrap();
            let srv = c.server_mut(&id).ok_or("сервер не найден")?;
            srv.report.incompatible.clear();
            srv.clone()
        };
        state.save()?;
        Ok(report_info_for(&app, &s, false))
    })
    .await
}

#[tauri::command]
pub async fn report_status(app: AppHandle, id: String, report: String, status: String, note: String) -> R<()> {
    bg(move || {
        let state = app.state::<AppState>();
        let s = server_of(&state, &id)?;
        pcm_core::reports::set_status(&s.dir(), &report, &status, &note).map_err(e)?;
        // игрок сейчас в игре — сообщим сразу, иначе при следующем входе
        if let Some(r) = pcm_core::reports::list(&s.dir()).into_iter().find(|r| r.id == report) {
            let online: Vec<String> = state.pm.status(&id).players.into_iter().filter(|p| p.eq_ignore_ascii_case(&r.player)).collect();
            if !online.is_empty() {
                crate::social::report_feedback(&app, &id, &online);
            }
        }
        Ok(())
    })
    .await
}

#[tauri::command]
pub fn lag_profiles(app: AppHandle, id: String) -> R<crate::scheduler::ProfilesInfo> {
    let state = app.state::<AppState>();
    let s = server_of(&state, &id)?;
    Ok(crate::scheduler::profiles(&app, &id, &s.dir()))
}

#[tauri::command]
pub fn lag_profile_now(app: AppHandle, id: String) -> R<()> {
    let state = app.state::<AppState>();
    if !state.pm.is_running(&id) {
        return Err("сервер не запущен".into());
    }
    let tps = app.state::<crate::scheduler::Sched>().servers.lock().unwrap().get(&id).and_then(|x| x.history.back().map(|t| t.tps as f64));
    if !crate::scheduler::start_profile(&app, &id, tps, "manual") {
        return Err("профиль уже снимается".into());
    }
    Ok(())
}

#[derive(Serialize)]
pub struct IssueLink {
    url: String,
    /// Текст для вставки, если трекер не GitHub (форму там не заполнить ссылкой)
    body: String,
    github: bool,
}

/// «Сообщить автору мода»: ссылка на трекер мода (для GitHub — с заполненной формой).
#[tauri::command]
pub async fn report_issue(app: AppHandle, id: String, report: String) -> R<IssueLink> {
    bg(move || {
        let state = app.state::<AppState>();
        let s = server_of(&state, &id)?;
        let r = pcm_core::reports::list(&s.dir()).into_iter().find(|r| r.id == report).ok_or("репорт не найден")?;
        let (tracker, version) = if s.core.supports_mods() {
            let m = mods::list(&s.dir(), s.core.mod_loader(), &s.mods);
            let hit = m.mods.into_iter().find(|x| x.id == r.target || x.meta.ids.iter().any(|i| *i == r.target));
            hit.map(|x| (if x.meta.issues.is_empty() { x.meta.homepage.clone() } else { x.meta.issues.clone() }, x.meta.version.clone())).unwrap_or_default()
        } else {
            let p = pcm_core::plugins::list(&s.dir());
            p.plugins.into_iter().find(|x| x.name.eq_ignore_ascii_case(&r.target) || x.name.eq_ignore_ascii_case(&r.target_name)).map(|x| (x.website.clone(), x.version.clone())).unwrap_or_default()
        };
        if tracker.trim().is_empty() {
            return Err("у этого мода/плагина не указан сайт или трекер ошибок".into());
        }
        let (title, body) = pcm_core::reports::issue_text(&r, &s, &version);
        let url = pcm_core::reports::issue_link(&tracker, &title, &body);
        Ok(IssueLink { github: url.contains("/issues/new?"), url, body })
    })
    .await
}

#[tauri::command]
pub async fn report_delete(app: AppHandle, id: String, report: String) -> R<()> {
    bg(move || {
        let state = app.state::<AppState>();
        pcm_core::reports::delete(&server_of(&state, &id)?.dir(), &report).map_err(e)
    })
    .await
}

#[tauri::command]
pub async fn report_image(app: AppHandle, id: String, report: String) -> R<Option<String>> {
    bg(move || {
        let state = app.state::<AppState>();
        pcm_core::reports::image(&server_of(&state, &id)?.dir(), &report).map_err(e)
    })
    .await
}

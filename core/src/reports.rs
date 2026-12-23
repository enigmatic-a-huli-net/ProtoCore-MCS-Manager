//! Баг-трекер: плагин (Paper/Spigot) или серверный мод (Forge, NeoForge, Fabric, гибриды),
//! который принимает от игроков /report и /repo и пишет их в папку `reports/` сервера.
//! Здесь — установка jar, файл настроек для них, чтение и обработка репортов.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::config::ServerEntry;
use crate::detect::{CoreKind, ModLoader};
use crate::{Error, Result};

mod jars {
    include!(concat!(env!("OUT_DIR"), "/embedded_jars.rs"));
}

const PLUGIN_FILE: &str = "ProtoCoreReport.jar";
/// Имя, под которым мод лежит в mods/ (одно для всех версий — проще заменять).
const MOD_FILE: &str = "ProtoCoreReport-mod.jar";
/// Строка, которую мод/плагин пишет в лог, когда загрузился.
pub const READY_MARK: &str = "[ProtoCore Report] ready";

pub const MIN_COOLDOWN: u32 = 3;
/// Кулдаун напоминания — не больше 2 минут
pub const MAX_COOLDOWN: u32 = 120;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ReportSettings {
    pub enabled: bool,
    /// Напоминание «Сообщить об ошибке можно командой /report» при ошибках в консоли
    pub reminder: bool,
    pub cooldown_sec: u32,
    /// Кто видит напоминание: all / reporters / ops
    pub reminder_to: String,
    pub reminder_text: String,
    /// Кто может отправлять репорты: all / ops / list
    pub reporters: String,
    pub reporter_list: Vec<String>,
    /// Быстрая команда /repo
    pub quick: bool,
    /// Уведомлять о новых репортах (Telegram/Discord)
    pub notify_new: bool,
    /// Сообщить игроку в игре, когда его репорт исправлен или отклонён
    pub notify_player: bool,
    /// Версии Minecraft, на которых сборка мода не запустилась (менеджер её откатил)
    pub incompatible: Vec<String>,
}

impl Default for ReportSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            reminder: true,
            cooldown_sec: 10,
            reminder_to: "all".into(),
            reminder_text: String::new(),
            reporters: "all".into(),
            reporter_list: vec![],
            quick: true,
            notify_new: true,
            notify_player: true,
            incompatible: vec![],
        }
    }
}

impl ReportSettings {
    pub fn cooldown(&self) -> u32 {
        self.cooldown_sec.clamp(MIN_COOLDOWN, MAX_COOLDOWN)
    }
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Plugin,
    Mod,
}

/// Сборка мода: загрузчик и диапазон версий Minecraft [min, max).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Build {
    pub loader: ModLoader,
    pub min: &'static str,
    pub max: Option<&'static str>,
    /// Версия, под которую собрана (часть имени файла)
    pub label: &'static str,
}

impl Build {
    pub fn file(&self) -> String {
        let l = match self.loader {
            ModLoader::Forge => "forge",
            ModLoader::NeoForge => "neoforge",
            ModLoader::Fabric | ModLoader::Quilt => "fabric",
        };
        format!("ProtoCoreReport-{l}-{}.jar", self.label)
    }
}

const fn b(loader: ModLoader, min: &'static str, max: Option<&'static str>, label: &'static str) -> Build {
    Build { loader, min, max, label }
}

use ModLoader::{Fabric, Forge, NeoForge};

/// Все сборки мода. Диапазон — от своей версии до следующей сборки: на промежуточных
/// версиях ставится ближайшая младшая сборка (если не заработает — менеджер её откатит).
pub const BUILDS: &[Build] = &[
    b(Forge, "1.16", Some("1.18"), "1.16.5"),
    b(Forge, "1.18", Some("1.19"), "1.18.2"),
    b(Forge, "1.19", Some("1.20"), "1.19.2"),
    b(Forge, "1.20", None, "1.20.1"),
    b(NeoForge, "1.20.2", Some("1.21.11"), "1.21.1"),
    b(NeoForge, "1.21.11", Some("26.1"), "1.21.11"),
    b(NeoForge, "26.1", Some("26.2"), "26.1"),
    b(NeoForge, "26.2", Some("26.3"), "26.2"),
    b(NeoForge, "26.3", None, "26.3"),
    b(Fabric, "1.16", Some("1.18"), "1.16.5"),
    b(Fabric, "1.18", Some("1.19"), "1.18.2"),
    b(Fabric, "1.19", Some("1.20"), "1.19.2"),
    b(Fabric, "1.20", Some("1.21"), "1.20.1"),
    b(Fabric, "1.21", Some("1.21.11"), "1.21.1"),
    b(Fabric, "1.21.11", Some("26.1"), "1.21.11"),
    b(Fabric, "26.1", Some("26.2"), "26.1"),
    b(Fabric, "26.2", Some("26.3"), "26.2"),
    b(Fabric, "26.3", None, "26.3"),
];

/// Числа версии: "1.21.1" → [1,21,1], "26.4-pre-3" → [26,4].
pub fn ver(v: &str) -> Option<Vec<u32>> {
    let core: String = v.trim().chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    let parts: Vec<u32> = core.split('.').filter(|p| !p.is_empty()).map(|p| p.parse().ok()).collect::<Option<_>>()?;
    if parts.len() < 2 {
        return None;
    }
    Some(parts)
}

fn cmp_ver(a: &[u32], b: &[u32]) -> std::cmp::Ordering {
    let n = a.len().max(b.len());
    for i in 0..n {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x.cmp(&y);
        }
    }
    std::cmp::Ordering::Equal
}

/// Что и как ставить на этот сервер.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub kind: Kind,
    /// Для мода — выбранная сборка
    pub build: Option<Build>,
    /// false — точной сборки под эту версию нет, ставится ближайшая
    pub exact: bool,
}

fn embedded_file(name: &str) -> &'static [u8] {
    jars::EMBEDDED.iter().find(|(n, _)| *n == name).map(|(_, b)| *b).unwrap_or(&[])
}

/// Подобрать сборку мода под загрузчик и версию (без учёта того, что встроено).
pub fn pick_build(loader: ModLoader, mc: &str) -> Option<(Build, bool)> {
    let loader = if loader == ModLoader::Quilt { Fabric } else { loader };
    let v = ver(mc)?;
    // NeoForge 1.20.1 — это ещё Forge (net.minecraftforge), ему подходит сборка Forge
    let loader = if loader == NeoForge && cmp_ver(&v, &[1, 20, 2]).is_lt() { Forge } else { loader };
    let all: Vec<&Build> = BUILDS.iter().filter(|b| b.loader == loader).collect();
    let min_of = |b: &Build| ver(b.min).unwrap();
    if let Some(b) = all.iter().find(|b| {
        cmp_ver(&min_of(b), &v).is_le() && b.max.map(|m| cmp_ver(&v, &ver(m).unwrap()).is_lt()).unwrap_or(true)
    }) {
        return Some((**b, true));
    }
    // ниже самой старой сборки — ближайшая старшая
    all.iter().min_by(|a, b| cmp_ver(&min_of(a), &min_of(b))).map(|b| (**b, false))
}

/// Чем ставить баг-трекер на этот сервер (или почему нельзя).
pub fn choose(s: &ServerEntry) -> std::result::Result<Choice, String> {
    // гибриды (Youer, Mohist, Arclight) — модом: так работает тост и не мешает Bukkit-прослойка
    if let Some(loader) = s.core.mod_loader() {
        let mc = s.mc_version.trim();
        if mc.is_empty() {
            return Err("версия Minecraft сервера не определена — укажи её в настройках сервера".into());
        }
        if s.report.incompatible.iter().any(|v| v == mc) {
            return Err(format!(
                "мод баг-трекера не запустился на Minecraft {mc}, менеджер его откатил. Нажми «Попробовать снова», если обновил ядро"
            ));
        }
        let Some((build, exact)) = pick_build(loader, mc) else {
            return Err(format!("не удалось разобрать версию Minecraft «{mc}»"));
        };
        let exact = exact && build_in_line(&build, mc);
        return Ok(Choice { kind: Kind::Mod, build: Some(build), exact });
    }
    if s.core.supports_plugins() {
        return Ok(Choice { kind: Kind::Plugin, build: None, exact: true });
    }
    match s.core {
        CoreKind::Vanilla => Err("на ванильном сервере нет ни плагинов, ни модов — баг-трекер поставить некуда".into()),
        _ => Err("ядро сервера не определено".into()),
    }
}

/// Под эту ли версию собрана сборка: та же линейка (1.20.x до своей версии включительно,
/// 1.21.11 отдельно от 1.21.1; у версий 26+ — те же два первых числа).
fn build_in_line(b: &Build, mc: &str) -> bool {
    let (Some(l), Some(v)) = (ver(b.label), ver(mc)) else { return false };
    if l[..2] != v[..2] {
        return false;
    }
    if l[0] >= 26 {
        return true;
    }
    let (lp, vp) = (l.get(2).copied().unwrap_or(0), v.get(2).copied().unwrap_or(0));
    if lp >= 11 {
        vp >= 11
    } else {
        vp <= lp
    }
}

pub fn kind_for(s: &ServerEntry) -> std::result::Result<Kind, String> {
    choose(s).map(|c| c.kind)
}

/// Файл jar для выбора (пусто — эта сборка не встроена в менеджер).
pub fn embedded_choice(c: &Choice) -> &'static [u8] {
    match (c.kind, c.build) {
        (Kind::Plugin, _) => embedded_file(PLUGIN_FILE),
        (Kind::Mod, Some(b)) => embedded_file(&b.file()),
        (Kind::Mod, None) => &[],
    }
}

fn jar_path(dir: &Path, kind: Kind) -> PathBuf {
    match kind {
        Kind::Plugin => dir.join("plugins").join(PLUGIN_FILE),
        Kind::Mod => dir.join("mods").join(MOD_FILE),
    }
}

pub fn installed(dir: &Path, kind: Kind) -> bool {
    jar_path(dir, kind).is_file()
}

/// Старые файлы баг-трекера в mods/ (имена прежних версий), кроме текущего.
fn stale_mod_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = fs::read_dir(dir.join("mods")) else { return vec![] };
    rd.filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            n.starts_with("ProtoCoreReport") && n.ends_with(".jar") && n != MOD_FILE
        })
        .collect()
}

/// Поставить или обновить jar. Возвращает true, если файл изменился (нужен перезапуск).
/// На гибриде заодно убирает плагин прошлой версии менеджера, чтобы /report не было дважды.
pub fn install(dir: &Path, c: &Choice) -> Result<bool> {
    let bytes = embedded_choice(c);
    if bytes.is_empty() {
        return Err(Error::other(match c.build {
            Some(b) => format!("сборка мода {} не встроена в эту версию менеджера", b.file()),
            None => "баг-трекер не встроен в эту сборку менеджера".into(),
        }));
    }
    let mut changed = false;
    if c.kind == Kind::Mod {
        for p in stale_mod_files(dir) {
            let _ = fs::remove_file(&p);
            changed = true;
        }
        if installed(dir, Kind::Plugin) {
            uninstall(dir, Kind::Plugin)?;
            changed = true;
        }
    }
    let p = jar_path(dir, c.kind);
    if fs::read(&p).map(|b| b == bytes).unwrap_or(false) {
        return Ok(changed);
    }
    fs::create_dir_all(p.parent().unwrap())?;
    let tmp = p.with_extension("jar.pcm-tmp");
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, &p)?;
    Ok(true)
}

/// Выключить: jar уходит в *_disabled/ (ничего не удаляется), репорты остаются.
pub fn uninstall(dir: &Path, kind: Kind) -> Result<()> {
    let mut files = vec![jar_path(dir, kind)];
    if kind == Kind::Mod {
        files.extend(stale_mod_files(dir));
    }
    for p in files {
        if p.is_file() {
            let to = dir.join(match kind {
                Kind::Plugin => "plugins_disabled",
                Kind::Mod => crate::mods::DISABLED_DIR,
            });
            fs::create_dir_all(&to)?;
            let dst = to.join(p.file_name().unwrap());
            let _ = fs::remove_file(&dst);
            fs::rename(&p, &dst)?;
        }
    }
    Ok(())
}

/// Сервер упал при запуске: виноват ли мод баг-трекера?
pub fn blamed(log: &str) -> bool {
    log.lines().any(|l| {
        let low = l.to_lowercase();
        low.contains("at net.protocore.report.")
            || ((low.contains("protocore_report") || low.contains("protocore report") || low.contains("protocorereport"))
                && ["error", "fail", "exception", "requires", "depends", "incompatible", "missing", "crash"].iter().any(|w| low.contains(w)))
    })
}

pub fn reports_dir(dir: &Path) -> PathBuf {
    dir.join("reports")
}

/// Список модов и плагинов, к которым игрок может отнести репорт.
pub fn targets(s: &ServerEntry) -> Vec<Value> {
    let dir = s.dir();
    let mut out = Vec::new();
    if s.core.supports_mods() {
        let r = crate::mods::list(&dir, s.core.mod_loader(), &s.mods);
        let mut mods: Vec<_> = r.mods.iter().filter(|m| m.enabled && !m.meta.library && !m.id.is_empty()).collect();
        mods.sort_by_key(|m| m.meta.name.to_lowercase());
        for m in mods {
            if m.id == MOD_ID {
                continue;
            }
            let name = if m.meta.name.is_empty() { m.id.clone() } else { m.meta.name.clone() };
            out.push(json!({ "id": m.id, "name": name, "kind": "mod" }));
        }
    }
    if s.core.supports_plugins() {
        let r = crate::plugins::list(&dir);
        let mut ps: Vec<_> = r.plugins.iter().filter(|p| p.enabled && p.name != "ProtoCoreReport").collect();
        ps.sort_by_key(|p| p.name.to_lowercase());
        for p in ps {
            out.push(json!({ "id": p.name.to_lowercase(), "name": p.name, "kind": "plugin" }));
        }
    }
    out
}

const MOD_ID: &str = "protocore_report";

/// reports/settings.json — его читает плагин/мод (и перечитывает на лету).
pub fn write_settings(s: &ServerEntry, lang: &str) -> Result<()> {
    let r = &s.report;
    let v = json!({
        "reporters": r.reporters,
        "reporter_list": r.reporter_list.iter().map(|x| x.trim()).filter(|x| !x.is_empty()).collect::<Vec<_>>(),
        "reminder": r.reminder,
        "reminder_to": r.reminder_to,
        "cooldown_sec": r.cooldown(),
        "reminder_text": r.reminder_text.trim(),
        "quick": r.quick,
        "lang": if lang == "en" { "en" } else { "ru" },
        "targets": targets(s),
    });
    let dir = reports_dir(&s.dir());
    fs::create_dir_all(&dir)?;
    let tmp = dir.join("settings.json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(&v)?)?;
    fs::rename(&tmp, dir.join("settings.json"))?;
    Ok(())
}

// ===================================================================== репорты

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Report {
    pub id: String,
    pub time: String,
    pub player: String,
    pub uuid: String,
    /// bug / feedback / idea
    #[serde(rename = "type")]
    pub kind: String,
    pub target: String,
    pub target_name: String,
    pub text: String,
    pub image_url: String,
    pub world: String,
    pub x: i64,
    pub y: i64,
    pub z: i64,
    pub source: String,
    /// new / progress / done / rejected
    pub status: String,
    pub note: String,
    /// скачанный скриншот лежит рядом
    #[serde(skip_deserializing)]
    pub has_image: bool,
    /// Игроку уже сообщили, что репорт решён
    #[serde(default)]
    pub notified: bool,
    /// Что было в консоли перед репортом (context.txt рядом)
    #[serde(skip_deserializing)]
    pub context: String,
    /// «Подпись» ошибки из консоли — по ней склеиваются похожие репорты
    #[serde(skip_deserializing)]
    pub signature: String,
}

/// id репорта из интерфейса — только безопасные символы.
fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() < 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn image_file(rd: &Path) -> Option<PathBuf> {
    ["png", "jpg", "jpeg", "gif", "webp"].iter().map(|e| rd.join(format!("screenshot.{e}"))).find(|p| p.is_file())
}

pub fn list(dir: &Path) -> Vec<Report> {
    let mut out = Vec::new();
    let Ok(rd) = fs::read_dir(reports_dir(dir)) else { return out };
    for e in rd.flatten() {
        let p = e.path();
        if !p.is_dir() || e.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let Ok(t) = fs::read_to_string(p.join("report.json")) else { continue };
        let Ok(mut r) = serde_json::from_str::<Report>(&t) else { continue };
        if !valid_id(&r.id) {
            continue;
        }
        if r.status.is_empty() {
            r.status = "new".into();
        }
        r.has_image = image_file(&p).is_some();
        r.context = fs::read_to_string(p.join("context.txt")).unwrap_or_default();
        r.signature = signature(&r.context);
        out.push(r);
    }
    out.sort_by(|a, b| b.id.cmp(&a.id));
    out
}

fn report_dir(dir: &Path, id: &str) -> Result<PathBuf> {
    if !valid_id(id) {
        return Err(Error::other("неверный id репорта"));
    }
    let p = reports_dir(dir).join(id);
    if !p.join("report.json").is_file() {
        return Err(Error::other("репорт не найден"));
    }
    Ok(p)
}

/// Сменить статус и заметку администратора (остальные поля не трогаются).
pub fn set_status(dir: &Path, id: &str, status: &str, note: &str) -> Result<()> {
    if !["new", "progress", "done", "rejected"].contains(&status) {
        return Err(Error::other("неизвестный статус"));
    }
    let p = report_dir(dir, id)?.join("report.json");
    let mut v: Value = serde_json::from_str(&fs::read_to_string(&p)?)?;
    v["status"] = json!(status);
    v["note"] = json!(note.chars().take(2000).collect::<String>());
    let tmp = p.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(&v)?)?;
    fs::rename(&tmp, &p)?;
    Ok(())
}

/// Сохранить, что было в консоли перед репортом (если ещё не сохранено).
pub fn save_context(dir: &Path, id: &str, text: &str) -> Result<()> {
    let p = report_dir(dir, id)?.join("context.txt");
    if p.exists() || text.trim().is_empty() {
        return Ok(());
    }
    fs::write(p, text)?;
    Ok(())
}

/// Отметить, что игроку сообщили о решении.
pub fn mark_notified(dir: &Path, id: &str) -> Result<()> {
    let p = report_dir(dir, id)?.join("report.json");
    let mut v: Value = serde_json::from_str(&fs::read_to_string(&p)?)?;
    v["notified"] = json!(true);
    let tmp = p.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(&v)?)?;
    fs::rename(&tmp, &p)?;
    Ok(())
}

/// Главная ошибка из контекста, без чисел и адресов: «java.lang.NullPointerException at com.simibubi.create…».
pub fn signature(context: &str) -> String {
    static NUM: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let num = NUM.get_or_init(|| regex::Regex::new(r"[0-9a-f]{6,}|\d+").unwrap());
    let lines: Vec<&str> = context.lines().collect();
    // ближайшая к репорту (последняя) ошибка — обычно она и есть причина
    let Some(i) = lines.iter().rposition(|l| {
        let t = l.trim_start();
        (t.contains("Exception") || t.contains("Error:")) && !t.starts_with("at ")
    }) else {
        return String::new();
    };
    // сообщение исключения + первая строка стека из кода мода (не java.*)
    let head = lines[i].split_once("]: ").map(|x| x.1).unwrap_or(lines[i]).trim();
    let head = head.split(": ").next().unwrap_or(head);
    let frame = lines[i + 1..]
        .iter()
        .take(25)
        .map(|l| l.trim())
        .find(|l| l.starts_with("at ") && !l.starts_with("at java.") && !l.starts_with("at jdk.") && !l.starts_with("at sun."))
        .map(|l| l.trim_start_matches("at ").split('(').next().unwrap_or("").to_string())
        .unwrap_or_default();
    let sig = if frame.is_empty() { head.to_string() } else { format!("{head} @ {frame}") };
    num.replace_all(&sig, "#").chars().take(200).collect()
}

/// Ссылка «сообщить автору мода»: для GitHub — сразу форма нового issue с заполненным текстом.
pub fn issue_link(tracker: &str, title: &str, body: &str) -> String {
    let enc = |s: &str| -> String {
        s.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
                _ => format!("%{b:02X}"),
            })
            .collect()
    };
    let t = tracker.trim().trim_end_matches('/');
    static GH: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let gh = GH.get_or_init(|| regex::Regex::new(r"^https?://github\.com/([\w.-]+)/([\w.-]+)").unwrap());
    if let Some(c) = gh.captures(t) {
        // тело урезаем: длинные ссылки браузер может не открыть
        let body: String = body.chars().take(5000).collect();
        return format!("https://github.com/{}/{}/issues/new?title={}&body={}", &c[1], c[2].trim_end_matches(".git"), enc(title), enc(&body));
    }
    t.to_string()
}

/// Текст для автора мода: что случилось, версии, контекст из консоли.
pub fn issue_text(r: &Report, server: &crate::config::ServerEntry, mod_version: &str) -> (String, String) {
    let title: String = format!("{}", r.text.lines().next().unwrap_or("").chars().take(90).collect::<String>());
    let mut body = format!(
        "**Description** (player report, translated by the server owner if needed):\n{}\n\n**Environment**\n- Minecraft: {}\n- Loader/core: {} {}\n- Mod: {} {}\n",
        r.text, server.mc_version, server.core.label(), server.loader_version, r.target_name, mod_version
    );
    if !r.context.trim().is_empty() {
        let ctx: String = r.context.chars().take(3500).collect();
        body.push_str(&format!("\n**Server log before the report**\n```\n{ctx}\n```\n"));
    }
    body.push_str("\n_Sent from ProtoCore-MCS-Manager bug tracker._");
    (title, body)
}

/// Сообщение игроку о решённом репорте — команда `tellraw` (JSON подходит и для SNBT в 1.21.5+).
pub fn feedback_command(r: &Report, en: bool) -> Option<String> {
    if !crate::players::valid_name(&r.player) {
        return None;
    }
    let (status, color) = match (r.status.as_str(), en) {
        ("done", false) => ("исправлено ✔", "green"),
        ("done", true) => ("fixed ✔", "green"),
        ("rejected", false) => ("отклонено", "gray"),
        ("rejected", true) => ("declined", "gray"),
        _ => return None,
    };
    let short: String = r.text.chars().take(50).collect();
    let short = if r.text.chars().count() > 50 { format!("{short}…") } else { short };
    let mut parts = vec![
        json!(""),
        json!({"text": "[Report] ", "color": "dark_purple"}),
        json!({"text": if en { "Your report " } else { "Твой репорт " }, "color": "white"}),
        json!({"text": format!("«{short}»"), "color": "gray", "italic": true}),
        json!({"text": " — ", "color": "white"}),
        json!({"text": status, "color": color, "bold": true}),
    ];
    if r.status == "done" {
        parts.push(json!({"text": if en { " Thanks!" } else { " Спасибо!" }, "color": "white"}));
    }
    let note = r.note.trim();
    if !note.is_empty() {
        let n: String = note.chars().take(200).collect();
        parts.push(json!({"text": format!("\n{} {n}", if en { "Admin:" } else { "Админ:" }), "color": "yellow"}));
    }
    Some(format!("tellraw {} {}", r.player, Value::Array(parts)))
}

/// Удалить: переносится в reports/.trash/ (на случай ошибки).
pub fn delete(dir: &Path, id: &str) -> Result<()> {
    let p = report_dir(dir, id)?;
    let trash = reports_dir(dir).join(".trash");
    fs::create_dir_all(&trash)?;
    let dst = trash.join(id);
    let _ = fs::remove_dir_all(&dst);
    fs::rename(&p, &dst)?;
    Ok(())
}

/// Скриншот репорта (data URI). Если есть только ссылка — скачать картинку один раз.
pub fn image(dir: &Path, id: &str) -> Result<Option<String>> {
    let rd = report_dir(dir, id)?;
    if image_file(&rd).is_none() {
        let r: Report = serde_json::from_str(&fs::read_to_string(rd.join("report.json"))?)?;
        let url = r.image_url.trim();
        if url.is_empty() {
            return Ok(None);
        }
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return Err(Error::other("ссылка на картинку не http(s)"));
        }
        let resp = crate::util::http()
            .get(url)
            .set("User-Agent", crate::net::UA)
            .call()
            .map_err(|e| Error::Network(format!("картинка не скачалась: {e}")))?;
        let ctype = resp.header("Content-Type").unwrap_or("").to_ascii_lowercase();
        let mut bytes = Vec::new();
        resp.into_reader().take(15 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > 15 * 1024 * 1024 {
            return Err(Error::other("картинка больше 15 МБ"));
        }
        let fmt = image::guess_format(&bytes).map_err(|_| {
            Error::other(if ctype.starts_with("text/html") {
                "по ссылке страница, а не картинка — нужна прямая ссылка на файл".to_string()
            } else {
                "по ссылке не картинка".to_string()
            })
        })?;
        let ext = match fmt {
            image::ImageFormat::Png => "png",
            image::ImageFormat::Jpeg => "jpg",
            image::ImageFormat::Gif => "gif",
            image::ImageFormat::WebP => "webp",
            _ => return Err(Error::other("неподдерживаемый формат картинки")),
        };
        fs::write(rd.join(format!("screenshot.{ext}")), &bytes)?;
    }
    let p = image_file(&rd).unwrap();
    let bytes = fs::read(&p)?;
    Ok(crate::util::image_to_data_uri(&bytes, 1600).or_else(|| crate::util::file_to_data_uri(&p)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds() {
        let mut s = ServerEntry { core: CoreKind::Paper, ..Default::default() };
        assert_eq!(kind_for(&s), Ok(Kind::Plugin));
        s.core = CoreKind::Youer;
        s.mc_version = "1.21.1".into();
        assert_eq!(kind_for(&s), Ok(Kind::Mod), "гибрид — модом");
        s.core = CoreKind::NeoForge;
        let c = choose(&s).unwrap();
        assert_eq!((c.build.unwrap().file(), c.exact), ("ProtoCoreReport-neoforge-1.21.1.jar".to_string(), true));
        s.report.incompatible = vec!["1.21.1".into()];
        assert!(kind_for(&s).is_err(), "откатили — больше не ставим");
        s.report.incompatible.clear();
        s.mc_version = String::new();
        assert!(kind_for(&s).is_err());
        s.core = CoreKind::Vanilla;
        assert!(kind_for(&s).is_err());
        let r = ReportSettings { cooldown_sec: 999, ..Default::default() };
        assert_eq!(r.cooldown(), 120);
    }

    #[test]
    fn issues() {
        let u = issue_link("https://github.com/Creators-of-Create/Create/issues", "Crash at farm", "line1\nline 2");
        assert_eq!(u, "https://github.com/Creators-of-Create/Create/issues/new?title=Crash%20at%20farm&body=line1%0Aline%202");
        assert_eq!(issue_link("https://discord.gg/abc", "t", "b"), "https://discord.gg/abc");
    }

    #[test]
    fn sig_and_feedback() {
        let ctx = "[12:00:01] [Server thread/ERROR]: Encountered an unexpected exception\njava.lang.NullPointerException: Cannot invoke \"x\" because 1234 is null\n\tat java.base/java.util.Objects.requireNonNull(Objects.java:233)\n\tat com.simibubi.create.content.Foo.tick(Foo.java:88)";
        assert_eq!(signature(ctx), "java.lang.NullPointerException @ com.simibubi.create.content.Foo.tick");
        assert_eq!(signature("all good"), "");
        let mut r: Report = serde_json::from_value(json!({"id": "20260101-120000-ab", "player": "Steve", "type": "bug", "text": "сервер падает у фермы", "status": "done", "note": "обновил Create"})).unwrap();
        let c = feedback_command(&r, false).unwrap();
        assert!(c.starts_with("tellraw Steve [\"\","), "{c}");
        assert!(c.contains("исправлено") && c.contains("обновил Create"));
        r.status = "new".into();
        assert!(feedback_command(&r, false).is_none());
        r.status = "done".into();
        r.player = "bad name;".into();
        assert!(feedback_command(&r, false).is_none());
    }

    #[test]
    fn pick() {
        let f = |l, v| pick_build(l, v).map(|(b, e)| (b.file(), e && build_in_line(&b, v)));
        let s = |x: &str, e| Some((x.to_string(), e));
        assert_eq!(f(NeoForge, "1.21.1"), s("ProtoCoreReport-neoforge-1.21.1.jar", true));
        assert_eq!(f(NeoForge, "1.21.4"), s("ProtoCoreReport-neoforge-1.21.1.jar", false));
        assert_eq!(f(NeoForge, "1.21.11"), s("ProtoCoreReport-neoforge-1.21.11.jar", true));
        assert_eq!(f(NeoForge, "26.1.2"), s("ProtoCoreReport-neoforge-26.1.jar", true));
        assert_eq!(f(NeoForge, "26.3.1"), s("ProtoCoreReport-neoforge-26.3.jar", true));
        assert_eq!(f(NeoForge, "27.1"), s("ProtoCoreReport-neoforge-26.3.jar", false));
        assert_eq!(f(NeoForge, "1.20.1"), s("ProtoCoreReport-forge-1.20.1.jar", true), "NeoForge 1.20.1 = Forge");
        assert_eq!(f(Forge, "1.20.1"), s("ProtoCoreReport-forge-1.20.1.jar", true));
        assert_eq!(f(Forge, "1.21.1"), s("ProtoCoreReport-forge-1.20.1.jar", false));
        assert_eq!(f(Forge, "1.19.4"), s("ProtoCoreReport-forge-1.19.2.jar", false));
        assert_eq!(f(Forge, "1.12.2"), s("ProtoCoreReport-forge-1.16.5.jar", false));
        assert_eq!(f(Fabric, "1.20.4"), s("ProtoCoreReport-fabric-1.20.1.jar", false));
        assert_eq!(f(ModLoader::Quilt, "1.20.1"), s("ProtoCoreReport-fabric-1.20.1.jar", true));
        assert_eq!(f(Fabric, "26.4-pre-3"), s("ProtoCoreReport-fabric-26.3.jar", false));
        assert!(blamed("\tat net.protocore.report.ReportMod.<init>(ReportMod.java:20)"));
        assert!(blamed("Mod protocore_report requires fabric-api 0.92 or later"));
        assert!(!blamed("[main/INFO]: - protocore_report 2.0.0"));
    }

    #[test]
    fn read_status_delete() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        let rd = reports_dir(d).join("20261202-001530-ab12");
        fs::create_dir_all(&rd).unwrap();
        fs::write(rd.join("report.json"), r#"{"id":"20261202-001530-ab12","player":"Steve","type":"bug","text":"мост","target":"create","target_name":"Create","status":"new","x":1,"y":2,"z":3}"#).unwrap();
        // мусор и служебные папки не мешают
        fs::create_dir_all(reports_dir(d).join(".trash")).unwrap();
        fs::create_dir_all(reports_dir(d).join("broken")).unwrap();
        fs::write(reports_dir(d).join("broken/report.json"), "{oops").unwrap();
        let l = list(d);
        assert_eq!(l.len(), 1);
        assert_eq!((l[0].kind.as_str(), l[0].player.as_str()), ("bug", "Steve"));
        set_status(d, &l[0].id, "done", "исправлено в 1.2").unwrap();
        let v: Value = serde_json::from_str(&fs::read_to_string(rd.join("report.json")).unwrap()).unwrap();
        assert_eq!((v["status"].as_str(), v["note"].as_str(), v["player"].as_str()), (Some("done"), Some("исправлено в 1.2"), Some("Steve")));
        assert!(set_status(d, "../x", "done", "").is_err());
        assert!(set_status(d, &l[0].id, "hacked", "").is_err());
        delete(d, &l[0].id).unwrap();
        assert!(list(d).is_empty() && reports_dir(d).join(".trash/20261202-001530-ab12/report.json").is_file());
    }

    #[test]
    fn settings_file() {
        let t = tempfile::tempdir().unwrap();
        let mut s = ServerEntry { path: t.path().to_string_lossy().into(), core: CoreKind::Paper, ..Default::default() };
        s.report.cooldown_sec = 500;
        s.report.reporter_list = vec![" Steve ".into(), "".into()];
        write_settings(&s, "ru").unwrap();
        let v: Value = serde_json::from_str(&fs::read_to_string(reports_dir(t.path()).join("settings.json")).unwrap()).unwrap();
        assert_eq!(v["cooldown_sec"], 120);
        assert_eq!(v["reporter_list"], json!(["Steve"]));
    }
}

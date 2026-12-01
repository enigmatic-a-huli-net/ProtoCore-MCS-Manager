//! Баг-трекер: плагин (Paper/Spigot/гибриды) или серверный мод (NeoForge 1.21.1),
//! который принимает от игроков /report и /repo и пишет их в папку `reports/` сервера.
//! Здесь — установка jar, файл настроек для них, чтение и обработка репортов.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::config::ServerEntry;
use crate::detect::CoreKind;
use crate::{Error, Result};

pub const PLUGIN_JAR: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/ProtoCoreReport.jar"));
pub const MOD_JAR: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/ProtoCoreReport-neoforge.jar"));
const PLUGIN_FILE: &str = "ProtoCoreReport.jar";
const MOD_FILE: &str = "ProtoCoreReport-neoforge-1.21.1.jar";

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

/// Чем ставить баг-трекер на этот сервер (или почему нельзя).
pub fn kind_for(s: &ServerEntry) -> std::result::Result<Kind, String> {
    if s.core.supports_plugins() {
        return Ok(Kind::Plugin);
    }
    match s.core {
        CoreKind::NeoForge => {
            let v = s.mc_version.trim();
            if v == "1.21" || v == "1.21.1" {
                Ok(Kind::Mod)
            } else {
                Err(format!("мод баг-трекера пока есть только для NeoForge 1.21.1, а здесь Minecraft {v}"))
            }
        }
        CoreKind::Fabric | CoreKind::Quilt => Err("для Fabric/Quilt баг-трекера пока нет".into()),
        CoreKind::Forge => Err("для Forge баг-трекера пока нет".into()),
        CoreKind::Vanilla => Err("на ванильном сервере нет ни плагинов, ни модов — баг-трекер поставить некуда".into()),
        _ => Err("ядро сервера не определено".into()),
    }
}

pub fn embedded(kind: Kind) -> &'static [u8] {
    match kind {
        Kind::Plugin => PLUGIN_JAR,
        Kind::Mod => MOD_JAR,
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

/// Поставить или обновить jar. Возвращает true, если файл изменился (нужен перезапуск).
pub fn install(dir: &Path, kind: Kind) -> Result<bool> {
    let bytes = embedded(kind);
    if bytes.is_empty() {
        return Err(Error::other("баг-трекер не встроен в эту сборку менеджера"));
    }
    let p = jar_path(dir, kind);
    if fs::read(&p).map(|b| b == bytes).unwrap_or(false) {
        return Ok(false);
    }
    fs::create_dir_all(p.parent().unwrap())?;
    let tmp = p.with_extension("jar.pcm-tmp");
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, &p)?;
    Ok(true)
}

/// Выключить: jar уходит в *_disabled/ (ничего не удаляется), репорты остаются.
pub fn uninstall(dir: &Path, kind: Kind) -> Result<()> {
    let p = jar_path(dir, kind);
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
    Ok(())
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
        assert_eq!(kind_for(&s), Ok(Kind::Plugin), "гибрид — плагином");
        s.core = CoreKind::NeoForge;
        s.mc_version = "1.21.1".into();
        assert_eq!(kind_for(&s), Ok(Kind::Mod));
        s.mc_version = "1.20.1".into();
        assert!(kind_for(&s).is_err());
        s.core = CoreKind::Vanilla;
        assert!(kind_for(&s).is_err());
        let r = ReportSettings { cooldown_sec: 999, ..Default::default() };
        assert_eq!(r.cooldown(), 120);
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

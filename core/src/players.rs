//! Игроки: история заходов, IP (поиск твинков), чат, журнал команд,
//! а также списки сервера (операторы, белый список, баны) из его JSON-файлов.
//!
//! История собирается менеджером из консоли и хранится в
//! `data/players-<id сервера>.json` рядом с менеджером — она переживает перезапуски.

use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Result;

const CHAT_CAP: usize = 1000;
const AUDIT_CAP: usize = 500;

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Join { name: String },
    Login { name: String, ip: String },
    Leave { name: String },
    Chat { name: String, msg: String },
}

fn re(p: &'static str) -> Regex {
    Regex::new(p).unwrap()
}

macro_rules! rx {
    ($n:ident, $p:expr) => {
        fn $n() -> &'static Regex {
            static R: OnceLock<Regex> = OnceLock::new();
            R.get_or_init(|| re($p))
        }
    };
}

rx!(r_login, r"\]: (\.?[A-Za-z0-9_]{2,16})\[/([0-9a-fA-F.:]+?):\d+\] logged in with entity id");
rx!(r_join, r"\]: (\.?[A-Za-z0-9_]{2,16}) joined the game");
rx!(r_leave, r"\]: (\.?[A-Za-z0-9_]{2,16}) (?:left the game|lost connection)");
rx!(r_chat, r"\]: (?:\[Not Secure\] )?<(\.?[A-Za-z0-9_]{2,16})> (.+)$");

pub fn parse(line: &str) -> Option<Event> {
    if let Some(c) = r_login().captures(line) {
        return Some(Event::Login { name: c[1].into(), ip: c[2].into() });
    }
    if let Some(c) = r_join().captures(line) {
        return Some(Event::Join { name: c[1].into() });
    }
    if let Some(c) = r_leave().captures(line) {
        return Some(Event::Leave { name: c[1].into() });
    }
    if let Some(c) = r_chat().captures(line) {
        return Some(Event::Chat { name: c[1].into(), msg: c[2].into() });
    }
    None
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PlayerRec {
    pub first_seen: i64,
    pub last_seen: i64,
    /// секунд на сервере всего
    pub total_secs: i64,
    pub sessions: u32,
    pub ips: Vec<String>,
    /// когда зашёл в текущую сессию (0 — не в игре)
    #[serde(default)]
    pub online_since: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatLine {
    pub ts: i64,
    pub name: String,
    pub msg: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditLine {
    pub ts: i64,
    pub cmd: String,
    /// откуда: console / bot / schedule
    pub by: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PlayerDb {
    pub players: BTreeMap<String, PlayerRec>,
    pub chat: VecDeque<ChatLine>,
    pub audit: VecDeque<AuditLine>,
    /// Если задано — IP хранятся только хэшем (для поиска твинков этого достаточно)
    #[serde(skip)]
    pub ip_salt: Option<String>,
    /// Заметки администратора об игроках
    #[serde(default)]
    pub notes: BTreeMap<String, String>,
    /// Временные баны: имя → до какого времени (менеджер сам снимет бан)
    #[serde(default)]
    pub tempbans: BTreeMap<String, TempBan>,
    /// Онлайн раз в 5 минут: (время, игроков) — для графика за 30 дней
    #[serde(default)]
    pub samples: VecDeque<(i64, u16)>,
    /// Кого не пустил белый список (заявки на вход)
    #[serde(default)]
    pub requests: VecDeque<WlRequest>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TempBan {
    pub until: i64,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WlRequest {
    pub name: String,
    pub ts: i64,
    /// сколько раз пытался зайти
    pub tries: u32,
}

const SAMPLES_CAP: usize = 30 * 24 * 12;
const REQUESTS_CAP: usize = 50;

impl PlayerDb {
    /// Записать онлайн (не чаще раза в 4 минуты).
    pub fn sample(&mut self, t: i64, online: usize) -> bool {
        if self.samples.back().map(|(ts, _)| t - ts < 240).unwrap_or(false) {
            return false;
        }
        self.samples.push_back((t, online.min(u16::MAX as usize) as u16));
        while self.samples.len() > SAMPLES_CAP {
            self.samples.pop_front();
        }
        true
    }

    /// Игрока не пустил белый список. true — новая заявка (о ней стоит сообщить).
    pub fn request(&mut self, name: &str, t: i64) -> bool {
        if let Some(r) = self.requests.iter_mut().find(|r| r.name.eq_ignore_ascii_case(name)) {
            // сервер пишет об одном отказе двумя строками («Disconnecting…» и «lost connection…»)
            if t - r.ts < 5 {
                return false;
            }
            r.tries += 1;
            let fresh = t - r.ts > 3600;
            r.ts = t;
            return fresh;
        }
        self.requests.push_back(WlRequest { name: name.to_string(), ts: t, tries: 1 });
        while self.requests.len() > REQUESTS_CAP {
            self.requests.pop_front();
        }
        true
    }

    pub fn drop_request(&mut self, name: &str) {
        self.requests.retain(|r| !r.name.eq_ignore_ascii_case(name));
    }

    /// Истёкшие временные баны (их надо снять командой pardon).
    pub fn expired_bans(&self, t: i64) -> Vec<String> {
        self.tempbans.iter().filter(|(_, b)| b.until <= t).map(|(n, _)| n.clone()).collect()
    }
}

/// Строка «не пустил белый список» → имя игрока.
/// Vanilla/Paper: «Disconnecting Steve (/1.2.3.4:5): You are not white-listed on this server!»,
/// новые версии: «Steve (/1.2.3.4:5) lost connection: You are not whitelisted on this server!»
pub fn whitelist_reject(line: &str) -> Option<String> {
    static R: OnceLock<[Regex; 3]> = OnceLock::new();
    let low = line.to_lowercase();
    if !(low.contains("not white-listed") || low.contains("not whitelisted")) {
        return None;
    }
    let rs = R.get_or_init(|| {
        [
            re(r"name=([A-Za-z0-9_]{2,16})[,\]]"),
            re(r"Disconnecting ([A-Za-z0-9_]{2,16}) \(/"),
            re(r"([A-Za-z0-9_]{2,16}) \(/[^)]*\) lost connection"),
        ]
    });
    rs.iter().find_map(|r| r.captures(line).map(|c| c[1].to_string()))
}

/// Что видно о игроке онлайн (`data get entity <ник>`).
#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct Live {
    pub health: Option<f32>,
    pub food: Option<i32>,
    pub xp_level: Option<i32>,
    pub pos: Option<[f64; 3]>,
    pub dimension: String,
    /// 0 выживание, 1 творческий, 2 приключение, 3 наблюдатель
    pub gamemode: Option<i32>,
    pub inventory: Vec<InvItem>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct InvItem {
    pub slot: i32,
    pub id: String,
    pub count: i32,
}

/// Разбор вывода `data get entity <ник>` (SNBT в одну строку).
pub fn parse_entity(text: &str) -> Live {
    static NUM: OnceLock<Regex> = OnceLock::new();
    static POS: OnceLock<Regex> = OnceLock::new();
    static DIM: OnceLock<Regex> = OnceLock::new();
    let num = NUM.get_or_init(|| re(r"\b(Health|foodLevel|XpLevel|playerGameType):\s*(-?[0-9.]+)[bsfdL]?"));
    let mut l = Live::default();
    for c in num.captures_iter(text) {
        let v: f64 = c[2].parse().unwrap_or(0.0);
        match &c[1] {
            "Health" => l.health = Some(v as f32),
            "foodLevel" => l.food = Some(v as i32),
            "XpLevel" => l.xp_level = Some(v as i32),
            _ => l.gamemode = Some(v as i32),
        }
    }
    if let Some(c) = POS.get_or_init(|| re(r"\bPos:\s*\[\s*(-?[0-9.]+)d?,\s*(-?[0-9.]+)d?,\s*(-?[0-9.]+)d?")).captures(text) {
        l.pos = Some([c[1].parse().unwrap_or(0.0), c[2].parse().unwrap_or(0.0), c[3].parse().unwrap_or(0.0)]);
    }
    if let Some(c) = DIM.get_or_init(|| re(r#"\bDimension:\s*"([^"]+)""#)).captures(text) {
        l.dimension = c[1].to_string();
    }
    // Inventory: [{Slot: 0b, id: "minecraft:stone", count: 64}, …] — в старых версиях Count: 64b
    if let Some(start) = text.find("Inventory: [") {
        let inv = &text[start..];
        // идём по объектам верхнего уровня списка
        let mut depth = 0i32;
        let mut cur = String::new();
        for ch in inv["Inventory: [".len()..].chars() {
            match ch {
                '{' => {
                    depth += 1;
                    if depth == 1 {
                        cur.clear();
                        continue;
                    }
                }
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        if let Some(it) = inv_item(&cur) {
                            l.inventory.push(it);
                        }
                        continue;
                    }
                }
                ']' if depth == 0 => break,
                _ => {}
            }
            if depth >= 1 {
                cur.push(ch);
            }
        }
    }
    l
}

fn inv_item(obj: &str) -> Option<InvItem> {
    static SLOT: OnceLock<Regex> = OnceLock::new();
    static ID: OnceLock<Regex> = OnceLock::new();
    static CNT: OnceLock<Regex> = OnceLock::new();
    // только поля верхнего уровня объекта: вложенные (components) вырезаем
    let mut top = String::new();
    let mut d = 0;
    for ch in obj.chars() {
        match ch {
            '{' | '[' => d += 1,
            '}' | ']' => d -= 1,
            _ if d == 0 => top.push(ch),
            _ => {}
        }
    }
    let slot = SLOT.get_or_init(|| re(r"\bSlot:\s*(-?\d+)b?")).captures(&top)?[1].parse().ok()?;
    let id = ID.get_or_init(|| re(r#"\bid:\s*"([^"]+)""#)).captures(&top)?[1].to_string();
    let count = CNT.get_or_init(|| re(r"\b[Cc]ount:\s*(\d+)b?")).captures(&top).and_then(|c| c[1].parse().ok()).unwrap_or(1);
    Some(InvItem { slot, id, count })
}

/// Команда серверу для действия с игроком (имя и аргументы проверяются).
pub fn action_command(action: &str, name: &str, arg: &str) -> std::result::Result<String, String> {
    let needs_name = !matches!(action, "whitelist_on" | "whitelist_off");
    if needs_name && !valid_name(name) {
        return Err("недопустимое имя игрока".into());
    }
    let arg: String = arg.chars().filter(|c| !c.is_control()).take(200).collect();
    let arg = arg.trim();
    let item_ok = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "_:./-".contains(c));
    Ok(match action {
        "op" => format!("op {name}"),
        "deop" => format!("deop {name}"),
        "kick" => format!("kick {name} {arg}").trim().to_string(),
        "ban" | "tempban" => format!("ban {name} {arg}").trim().to_string(),
        "pardon" => format!("pardon {name}"),
        "whitelist_add" => format!("whitelist add {name}"),
        "whitelist_remove" => format!("whitelist remove {name}"),
        "whitelist_on" => "whitelist on".into(),
        "whitelist_off" => "whitelist off".into(),
        "gm_survival" => format!("gamemode survival {name}"),
        "gm_creative" => format!("gamemode creative {name}"),
        "gm_adventure" => format!("gamemode adventure {name}"),
        "gm_spectator" => format!("gamemode spectator {name}"),
        "tp_to" => {
            if !valid_name(arg) {
                return Err("укажи ник игрока, к которому телепортировать".into());
            }
            format!("tp {name} {arg}")
        }
        "tp_pos" => {
            let parts: Vec<&str> = arg.split_whitespace().collect();
            if parts.len() != 3 || !parts.iter().all(|p| p.trim_start_matches(['~', '-']).replace('.', "").chars().all(|c| c.is_ascii_digit())) {
                return Err("координаты: три числа через пробел, например 0 80 0".into());
            }
            format!("tp {name} {}", parts.join(" "))
        }
        "tell" => {
            if arg.is_empty() {
                return Err("пустое сообщение".into());
            }
            format!("tell {name} {arg}")
        }
        "give" => {
            let mut it = arg.split_whitespace();
            let item = it.next().unwrap_or("");
            let count: u32 = it.next().and_then(|c| c.parse().ok()).unwrap_or(1).clamp(1, 6400);
            if !item_ok(item) {
                return Err("предмет: id вида minecraft:diamond".into());
            }
            let item = if item.contains(':') { item.to_string() } else { format!("minecraft:{item}") };
            format!("give {name} {item} {count}")
        }
        "xp" => {
            let n: i32 = arg.parse().map_err(|_| "уровни — число".to_string())?;
            format!("xp add {name} {} levels", n.clamp(-10000, 10000))
        }
        "heal" => format!("effect give {name} minecraft:instant_health 1 20"),
        "feed" => format!("effect give {name} minecraft:saturation 1 20"),
        "clear_effects" => format!("effect clear {name}"),
        "clear_inventory" => format!("clear {name}"),
        "kill" => format!("kill {name}"),
        _ => return Err("неизвестное действие".into()),
    })
}

/// Своя кнопка: шаблон команды с {player}.
pub fn custom_command(template: &str, name: &str) -> std::result::Result<String, String> {
    if !valid_name(name) {
        return Err("недопустимое имя игрока".into());
    }
    let t = template.trim().trim_start_matches('/');
    if t.is_empty() || t.contains(['\n', '\r']) {
        return Err("пустая или многострочная команда".into());
    }
    Ok(t.replace("{player}", name).replace("{name}", name))
}

fn is_local_ip(ip: &str) -> bool {
    ip.starts_with("127.") || ip.starts_with("192.168.") || ip.starts_with("10.") || ip == "::1"
}

/// Хэш IP с солью этой установки: одинаковые IP дают одинаковый хэш, но сам адрес не восстановить.
pub fn hash_ip(salt: &str, ip: &str) -> String {
    use sha2::{Digest, Sha256};
    if ip.starts_with('#') || is_local_ip(ip) {
        return ip.to_string();
    }
    let h = Sha256::digest(format!("{salt}|{ip}").as_bytes());
    format!("#{}", h.iter().take(5).map(|b| format!("{b:02x}")).collect::<String>())
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

impl PlayerDb {
    pub fn file(data_dir: &Path, server_id: &str) -> PathBuf {
        data_dir.join(format!("players-{server_id}.json"))
    }

    pub fn load(path: &Path) -> Self {
        fs::read_to_string(path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(p) = path.parent() {
            fs::create_dir_all(p)?;
        }
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_string(self)?)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Применить событие. Возвращает true, если что-то изменилось.
    pub fn apply(&mut self, ev: &Event) -> bool {
        self.apply_at(ev, now())
    }

    pub fn apply_at(&mut self, ev: &Event, t: i64) -> bool {
        match ev {
            Event::Login { name, ip } => {
                let ip = &match &self.ip_salt {
                    Some(s) => hash_ip(s, ip),
                    None => ip.clone(),
                };
                let r = self.players.entry(name.clone()).or_default();
                if !r.ips.contains(ip) {
                    r.ips.push(ip.clone());
                    if r.ips.len() > 20 {
                        r.ips.remove(0);
                    }
                }
                true
            }
            Event::Join { name } => {
                let r = self.players.entry(name.clone()).or_default();
                if r.first_seen == 0 {
                    r.first_seen = t;
                }
                r.last_seen = t;
                r.sessions += 1;
                r.online_since = t;
                true
            }
            Event::Leave { name } => {
                if let Some(r) = self.players.get_mut(name) {
                    if r.online_since > 0 {
                        r.total_secs += (t - r.online_since).max(0);
                        r.online_since = 0;
                    }
                    r.last_seen = t;
                    true
                } else {
                    false
                }
            }
            Event::Chat { name, msg } => {
                self.chat.push_back(ChatLine { ts: t, name: name.clone(), msg: msg.clone() });
                while self.chat.len() > CHAT_CAP {
                    self.chat.pop_front();
                }
                true
            }
        }
    }

    /// Включили хранение хэшей — переводим уже сохранённые адреса.
    pub fn hash_existing(&mut self) -> bool {
        let Some(salt) = self.ip_salt.clone() else { return false };
        let mut changed = false;
        for r in self.players.values_mut() {
            for ip in r.ips.iter_mut() {
                let h = hash_ip(&salt, ip);
                if h != *ip {
                    *ip = h;
                    changed = true;
                }
            }
            r.ips.dedup();
        }
        changed
    }

    /// Сервер остановился — все сессии закрываются.
    pub fn close_all(&mut self) {
        let t = now();
        for r in self.players.values_mut() {
            if r.online_since > 0 {
                r.total_secs += (t - r.online_since).max(0);
                r.online_since = 0;
                r.last_seen = t;
            }
        }
    }

    pub fn audit(&mut self, cmd: &str, by: &str) {
        self.audit.push_back(AuditLine { ts: now(), cmd: cmd.to_string(), by: by.to_string() });
        while self.audit.len() > AUDIT_CAP {
            self.audit.pop_front();
        }
    }

    /// Возможные твинки: игроки, заходившие с одного IP.
    pub fn shared_ips(&self) -> Vec<(String, Vec<String>)> {
        let mut by_ip: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for (n, r) in &self.players {
            for ip in &r.ips {
                // локальные адреса (сам хост, домашняя сеть) не показательны
                if is_local_ip(ip) {
                    continue;
                }
                by_ip.entry(ip).or_default().push(n.clone());
            }
        }
        by_ip.into_iter().filter(|(_, v)| v.len() > 1).map(|(k, v)| (k.to_string(), v)).collect()
    }
}

// ===================================================================== списки сервера

#[derive(Debug, Clone, Serialize, Default)]
pub struct ServerLists {
    pub ops: Vec<String>,
    pub whitelist: Vec<String>,
    pub banned: Vec<(String, String)>,
    pub banned_ips: Vec<(String, String)>,
    pub whitelist_on: bool,
    /// имя → uuid из usercache.json
    pub known: BTreeMap<String, String>,
}

fn names(path: &Path, field: &str) -> Vec<String> {
    let Ok(t) = fs::read_to_string(path) else { return vec![] };
    let Ok(v) = serde_json::from_str::<Value>(&t) else { return vec![] };
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x.get(field).and_then(Value::as_str).map(String::from))
        .collect()
}

fn with_reason(path: &Path, field: &str) -> Vec<(String, String)> {
    let Ok(t) = fs::read_to_string(path) else { return vec![] };
    let Ok(v) = serde_json::from_str::<Value>(&t) else { return vec![] };
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| {
            Some((
                x.get(field)?.as_str()?.to_string(),
                x.get("reason").and_then(Value::as_str).unwrap_or("").to_string(),
            ))
        })
        .collect()
}

pub fn lists(server_dir: &Path) -> ServerLists {
    let props = crate::props::read(server_dir);
    let wl = props.iter().any(|(k, v)| (k == "white-list" || k == "enforce-whitelist") && v == "true");
    let mut known = BTreeMap::new();
    if let Ok(t) = fs::read_to_string(server_dir.join("usercache.json")) {
        if let Ok(Value::Array(a)) = serde_json::from_str::<Value>(&t) {
            for x in a {
                if let (Some(n), Some(u)) = (x.get("name").and_then(Value::as_str), x.get("uuid").and_then(Value::as_str)) {
                    known.insert(n.to_string(), u.to_string());
                }
            }
        }
    }
    ServerLists {
        ops: names(&server_dir.join("ops.json"), "name"),
        whitelist: names(&server_dir.join("whitelist.json"), "name"),
        banned: with_reason(&server_dir.join("banned-players.json"), "name"),
        banned_ips: with_reason(&server_dir.join("banned-ips.json"), "ip"),
        whitelist_on: wl,
        known,
    }
}

/// Безопасное имя игрока для подстановки в команду.
pub fn valid_name(n: &str) -> bool {
    let n = n.strip_prefix('.').unwrap_or(n);
    (2..=16).contains(&n.len()) && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[cfg(test)]
mod tests_v2 {
    use super::*;

    #[test]
    fn wl_reject() {
        assert_eq!(whitelist_reject("[12:00:00] [Server thread/INFO]: Disconnecting Steve (/1.2.3.4:5555): You are not white-listed on this server!").as_deref(), Some("Steve"));
        assert_eq!(whitelist_reject("[12:00:00 INFO]: Alex_2 (/1.2.3.4:5555) lost connection: You are not whitelisted on this server!").as_deref(), Some("Alex_2"));
        assert_eq!(whitelist_reject("[12:00:00] [Server thread/INFO]: Disconnecting com.mojang.authlib.GameProfile@1[id=<null>,name=Bob,properties={}] (/1.2.3.4:1): You are not white-listed on this server!").as_deref(), Some("Bob"));
        assert_eq!(whitelist_reject("[12:00:00] [Server thread/INFO]: <Steve> You are not white-listed lol"), None);
    }

    #[test]
    fn entity() {
        let t = r#"Steve has the following entity data: {Health: 17.5f, foodLevel: 18, XpLevel: 7, playerGameType: 0, Dimension: "minecraft:the_nether", Pos: [12.5d, 64.0d, -3.25d], Inventory: [{count: 1, Slot: 0b, components: {"minecraft:damage": 5, "minecraft:enchantments": {levels: {"minecraft:sharpness": 3}}}, id: "minecraft:diamond_sword"}, {Slot: 1b, id: "minecraft:cobblestone", count: 64}, {Slot: 103b, id: "minecraft:iron_helmet", Count: 1b}], SelectedItemSlot: 0}"#;
        let l = parse_entity(t);
        assert_eq!(l.health, Some(17.5));
        assert_eq!(l.food, Some(18));
        assert_eq!(l.gamemode, Some(0));
        assert_eq!(l.dimension, "minecraft:the_nether");
        assert_eq!(l.pos, Some([12.5, 64.0, -3.25]));
        assert_eq!(l.inventory.len(), 3, "{:?}", l.inventory);
        assert_eq!(l.inventory[0], InvItem { slot: 0, id: "minecraft:diamond_sword".into(), count: 1 });
        assert_eq!(l.inventory[1].count, 64);
        assert_eq!(l.inventory[2].slot, 103);
    }

    #[test]
    fn actions() {
        assert_eq!(action_command("give", "Steve", "diamond 5").unwrap(), "give Steve minecraft:diamond 5");
        assert!(action_command("give", "Steve", "diamond; op me").is_err());
        assert!(action_command("op", "Steve; stop", "").is_err());
        assert_eq!(action_command("tp_pos", "Steve", "0 80 -12.5").unwrap(), "tp Steve 0 80 -12.5");
        assert!(action_command("tp_pos", "Steve", "0 80").is_err());
        assert_eq!(action_command("gm_creative", "Steve", "").unwrap(), "gamemode creative Steve");
        assert_eq!(custom_command("/give {player} bread 16", "Steve").unwrap(), "give Steve bread 16");
        assert!(custom_command("say a\nstop", "Steve").is_err());
        let mut db = PlayerDb::default();
        assert!(db.request("Steve", 1000));
        assert!(!db.request("steve", 1002), "дубль той же попытки");
        assert_eq!(db.requests[0].tries, 1);
        assert!(!db.request("steve", 1100));
        assert!(db.request("Steve", 5000));
        assert!(db.sample(0, 3));
        assert!(!db.sample(100, 3));
        db.tempbans.insert("Bob".into(), TempBan { until: 50, reason: String::new() });
        assert_eq!(db.expired_bans(60), vec!["Bob".to_string()]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_lines() {
        assert_eq!(
            parse("[12:00:00] [Server thread/INFO] [minecraft/PlayerList]: Steve[/93.1.2.3:51234] logged in with entity id 123 at (0.5, 64.0, 0.5)"),
            Some(Event::Login { name: "Steve".into(), ip: "93.1.2.3".into() })
        );
        assert_eq!(parse("[x] [Server thread/INFO]: Steve joined the game"), Some(Event::Join { name: "Steve".into() }));
        assert_eq!(parse("[x] [Server thread/INFO]: Steve left the game"), Some(Event::Leave { name: "Steve".into() }));
        assert_eq!(
            parse("[x] [Server thread/INFO]: [Not Secure] <Alex> привет всем"),
            Some(Event::Chat { name: "Alex".into(), msg: "привет всем".into() })
        );
        assert_eq!(parse("[x] [Server thread/INFO]: Done (3.2s)!"), None);
    }

    #[test]
    fn sessions_and_alts() {
        let mut db = PlayerDb::default();
        db.apply_at(&Event::Login { name: "A".into(), ip: "93.1.1.1".into() }, 100);
        db.apply_at(&Event::Join { name: "A".into() }, 100);
        db.apply_at(&Event::Leave { name: "A".into() }, 400);
        db.apply_at(&Event::Login { name: "B".into(), ip: "93.1.1.1".into() }, 500);
        db.apply_at(&Event::Join { name: "B".into() }, 500);
        let a = &db.players["A"];
        assert_eq!(a.total_secs, 300);
        assert_eq!(a.sessions, 1);
        assert_eq!(db.shared_ips(), vec![("93.1.1.1".to_string(), vec!["A".to_string(), "B".to_string()])]);
        db.close_all();
        assert_eq!(db.players["B"].online_since, 0);
        let t = tempfile::tempdir().unwrap();
        let p = PlayerDb::file(t.path(), "s1");
        db.save(&p).unwrap();
        assert_eq!(PlayerDb::load(&p).players.len(), 2);
    }

    #[test]
    fn names_validation() {
        assert!(valid_name("Steve_01"));
        assert!(valid_name(".BedrockGuy"));
        assert!(!valid_name("a; stop"));
        assert!(!valid_name("x"));
    }

    #[test]
    fn read_lists() {
        let t = tempfile::tempdir().unwrap();
        fs::write(t.path().join("ops.json"), r#"[{"uuid":"u1","name":"Admin","level":4}]"#).unwrap();
        fs::write(t.path().join("banned-players.json"), r#"[{"uuid":"u2","name":"Griefer","reason":"гриф"}]"#).unwrap();
        fs::write(t.path().join("server.properties"), "white-list=true\n").unwrap();
        let l = lists(t.path());
        assert_eq!(l.ops, vec!["Admin"]);
        assert_eq!(l.banned, vec![("Griefer".to_string(), "гриф".to_string())]);
        assert!(l.whitelist_on);
    }

    #[test]
    fn hashed_ips_still_find_alts() {
        let mut db = PlayerDb { ip_salt: Some("salt".into()), ..Default::default() };
        db.apply_at(&Event::Login { name: "A".into(), ip: "93.1.1.1".into() }, 1);
        db.apply_at(&Event::Login { name: "B".into(), ip: "93.1.1.1".into() }, 2);
        db.apply_at(&Event::Login { name: "C".into(), ip: "192.168.0.5".into() }, 3);
        let a = &db.players["A"].ips[0];
        assert!(a.starts_with('#') && !a.contains("93.1"));
        assert_eq!(db.shared_ips().len(), 1);
        assert_eq!(db.players["C"].ips[0], "192.168.0.5");
        // старые открытые адреса переводятся
        let mut old = PlayerDb::default();
        old.apply_at(&Event::Login { name: "X".into(), ip: "8.8.8.8".into() }, 1);
        old.ip_salt = Some("salt".into());
        assert!(old.hash_existing());
        assert!(old.players["X"].ips[0].starts_with('#'));
        // хэш не сохраняется в файл как настройка
        assert!(!serde_json::to_string(&db).unwrap().contains("ip_salt"));
    }
}

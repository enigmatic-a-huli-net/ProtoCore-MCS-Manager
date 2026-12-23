//! Proot — ИИ-помощник по серверу.
//!
//! Модель получает вопрос и краткую сводку о сервере, а за подробностями ходит сама
//! через инструменты (прочитать логи, конфиги, список модов…). Инструменты, которые
//! что-то меняют, не выполняются сразу: менеджер показывает пользователю, что именно
//! будет сделано, и ждёт «Применить» или «Отклонить».
//!
//! Провайдеры: Ollama (локально), OpenAI-совместимые API (OpenAI, OpenRouter, DeepSeek,
//! Groq, LM Studio…), Anthropic и Google Gemini. Внутри всё хранится в одном формате
//! ([`Msg`]) и переводится в формат провайдера перед каждым запросом.
//!
//! Перед отправкой из текста убираются IP-адреса и пароли ([`redact`]).

use std::sync::OnceLock;
use std::time::Duration;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{Error, Result};

// ===================================================================== настройки

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    #[default]
    Ollama,
    /// Любой API в формате OpenAI Chat Completions
    OpenAi,
    Anthropic,
    Gemini,
}

impl Provider {
    pub fn default_url(self) -> &'static str {
        match self {
            Provider::Ollama => "http://localhost:11434",
            Provider::OpenAi => "https://api.openai.com/v1",
            Provider::Anthropic => "https://api.anthropic.com",
            Provider::Gemini => "https://generativelanguage.googleapis.com/v1beta",
        }
    }

    pub fn needs_key(self) -> bool {
        !matches!(self, Provider::Ollama)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AiSettings {
    pub enabled: bool,
    pub provider: Provider,
    /// Пусто — адрес провайдера по умолчанию
    pub base_url: String,
    pub model: String,
    /// Хранится зашифрованным (DPAPI), см. config.rs
    pub api_key: String,
    /// Разрешить предлагать изменения (всегда с подтверждением)
    pub allow_actions: bool,
    /// Скрывать IP-адреса и пароли перед отправкой
    pub redact: bool,
    /// Сколько шагов (обращений к модели) на один вопрос
    pub max_steps: u32,
    /// Отвечать в Telegram на /proot (только чтение, без изменений)
    pub telegram: bool,
}

impl Default for AiSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: Provider::Ollama,
            base_url: String::new(),
            model: String::new(),
            api_key: String::new(),
            allow_actions: true,
            redact: true,
            max_steps: 10,
            telegram: false,
        }
    }
}

impl AiSettings {
    pub fn url(&self) -> String {
        let u = self.base_url.trim().trim_end_matches('/');
        if u.is_empty() {
            self.provider.default_url().to_string()
        } else {
            u.to_string()
        }
    }

    pub fn ready(&self) -> std::result::Result<(), String> {
        if !self.enabled {
            return Err("ИИ-помощник выключен — включи его в настройках менеджера".into());
        }
        if self.model.trim().is_empty() {
            return Err("не выбрана модель — выбери её в настройках менеджера (раздел «ИИ-помощник»)".into());
        }
        if self.provider.needs_key() && self.api_key.trim().is_empty() {
            return Err("не указан API-ключ — добавь его в настройках менеджера".into());
        }
        Ok(())
    }
}

// ===================================================================== сообщения

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub args: Value,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
    Tool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Msg {
    pub role: Role,
    pub text: String,
    /// Вызовы инструментов в ответе модели
    #[serde(default)]
    pub calls: Vec<ToolCall>,
    /// Для результата инструмента: какой вызов и какой инструмент
    #[serde(default)]
    pub call_id: String,
    #[serde(default)]
    pub tool: String,
    /// Ответ модели в формате провайдера — отправляется обратно как есть
    /// (у Gemini и Anthropic там подписи «размышлений», без них следующий запрос не примут)
    #[serde(default)]
    pub raw: Option<Value>,
}

impl Msg {
    pub fn user(text: impl Into<String>) -> Self {
        Msg { role: Role::User, text: text.into(), calls: vec![], call_id: String::new(), tool: String::new(), raw: None }
    }
    fn tool_result(call: &ToolCall, text: String) -> Self {
        Msg { role: Role::Tool, text, calls: vec![], call_id: call.id.clone(), tool: call.name.clone(), raw: None }
    }
}

/// Ответ модели за один шаг.
#[derive(Debug, Clone, Default)]
pub struct Reply {
    pub text: String,
    pub calls: Vec<ToolCall>,
    pub raw: Option<Value>,
}

// ===================================================================== инструменты

#[derive(Debug, Clone)]
pub struct ToolDef {
    pub name: &'static str,
    pub description: &'static str,
    /// JSON Schema параметров (объект)
    pub params: Value,
    /// Меняет что-то на сервере — только после подтверждения
    pub write: bool,
}

fn obj(props: Value, required: &[&str]) -> Value {
    json!({"type": "object", "properties": props, "required": required})
}

/// Инструменты Proot. Описания — по-английски: так их лучше понимают все модели.
pub fn tools() -> Vec<ToolDef> {
    let none = || obj(json!({}), &[]);
    vec![
        ToolDef {
            name: "server_overview",
            description: "Basic facts: core/loader and versions, Minecraft version, status (running/stopped/crashed), uptime, online players, port, Java, memory, folder.",
            params: none(),
            write: false,
        },
        ToolDef {
            name: "read_server_properties",
            description: "All key=value pairs of server.properties (passwords hidden). Use for questions about joining (online-mode, white-list, server-port, enforce-secure-profile), difficulty, view distance etc.",
            params: none(),
            write: false,
        },
        ToolDef {
            name: "console_tail",
            description: "Last lines of the live server console (what the manager saw since start).",
            params: obj(
                json!({
                    "lines": {"type": "integer", "description": "how many lines, 1..300 (default 80)"},
                    "problems_only": {"type": "boolean", "description": "only warnings, errors and stack traces"}
                }),
                &[],
            ),
            write: false,
        },
        ToolDef {
            name: "search_logs",
            description: "Search text in the server log files (logs/latest.log and older logs). Returns matching lines with file names.",
            params: obj(json!({"query": {"type": "string", "description": "text to find, case-insensitive"}}), &["query"]),
            write: false,
        },
        ToolDef {
            name: "analyze_crash",
            description: "Run the manager's crash/log analyzer on the latest crash report and console: known problems, guilty mods, fix hints.",
            params: none(),
            write: false,
        },
        ToolDef {
            name: "preflight_checks",
            description: "Run the manager's pre-launch checks: EULA, Java version, port busy, memory, disk space, etc.",
            params: none(),
            write: false,
        },
        ToolDef {
            name: "list_mods",
            description: "Installed mods (or plugins on Bukkit/Paper servers): file, id, version, enabled/disabled and why, missing dependencies, conflicts, client-only mods.",
            params: none(),
            write: false,
        },
        ToolDef {
            name: "list_config_files",
            description: "Config files of the server that can be read: bukkit.yml, spigot.yml, paper configs, config/*.toml of mods, plugin configs…",
            params: none(),
            write: false,
        },
        ToolDef {
            name: "read_config_file",
            description: "Read one config file of the server (path relative to the server folder, as returned by list_config_files).",
            params: obj(json!({"path": {"type": "string"}}), &["path"]),
            write: false,
        },
        ToolDef {
            name: "player_lists",
            description: "Operators, whitelist (and whether it is on), bans, online players and recent join/leave/kick events.",
            params: none(),
            write: false,
        },
        ToolDef {
            name: "network_info",
            description: "How players connect: local and public address, port, whether the port is reachable from the internet (checked only while the server runs).",
            params: none(),
            write: false,
        },
        ToolDef {
            name: "set_server_property",
            description: "Change one value in server.properties (the user will be asked to confirm). Most changes need a server restart.",
            params: obj(json!({"key": {"type": "string"}, "value": {"type": "string"}}), &["key", "value"]),
            write: true,
        },
        ToolDef {
            name: "set_config_value",
            description: "Change one value in a config file (path from list_config_files, key as shown by read_config_file, e.g. 'settings.connection-throttle'). The user will be asked to confirm.",
            params: obj(json!({"path": {"type": "string"}, "key": {"type": "string"}, "value": {"type": "string"}}), &["path", "key", "value"]),
            write: true,
        },
        ToolDef {
            name: "run_console_command",
            description: "Send a command to the running server console, without the leading slash (e.g. 'whitelist add Steve'). The user will be asked to confirm.",
            params: obj(json!({"command": {"type": "string"}}), &["command"]),
            write: true,
        },
        ToolDef {
            name: "set_mod_enabled",
            description: "Enable or disable a mod/plugin by its file name (from list_mods). Disabled files are moved aside, not deleted. The user will be asked to confirm.",
            params: obj(json!({"file": {"type": "string"}, "enabled": {"type": "boolean"}}), &["file", "enabled"]),
            write: true,
        },
        ToolDef {
            name: "server_control",
            description: "Start, stop or restart the server. The user will be asked to confirm.",
            params: obj(json!({"action": {"type": "string", "enum": ["start", "stop", "restart"]}}), &["action"]),
            write: true,
        },
    ]
}

pub fn tool(name: &str) -> Option<ToolDef> {
    tools().into_iter().find(|t| t.name == name)
}

// ===================================================================== скрытие данных

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).unwrap())
}

/// Убирает IP-адреса (кроме локальных) и значения паролей/токенов.
pub fn redact(text: &str) -> String {
    static IP4: OnceLock<Regex> = OnceLock::new();
    static IP6: OnceLock<Regex> = OnceLock::new();
    static SECRET: OnceLock<Regex> = OnceLock::new();
    let s = re(&IP4, r"\b(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})\b").replace_all(text, |c: &regex::Captures| {
        let full = &c[0];
        let local = full.starts_with("127.")
            || full.starts_with("10.")
            || full.starts_with("192.168.")
            || full == "0.0.0.0"
            || (full.starts_with("172.") && c[2].parse::<u8>().map(|b| (16..32).contains(&b)).unwrap_or(false));
        if local {
            full.to_string()
        } else {
            format!("{}.x.x.x", &c[1])
        }
    });
    let s = re(&IP6, r"\b(?:[0-9a-fA-F]{1,4}:){4,7}[0-9a-fA-F]{1,4}\b").replace_all(&s, "x:x:x:x");
    let s = re(&SECRET, r"(?im)^(\s*[\w.\-]*(?:password|passwd|secret|token|api[_-]?key)[\w.\-]*\s*[=:]\s*)(\S.*)$")
        .replace_all(&s, "$1***");
    s.into_owned()
}

/// Обрезать длинный результат инструмента (модели с маленьким контекстом иначе захлебнутся).
pub fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let head: String = text.chars().take(max * 2 / 3).collect();
    let tail: String = text.chars().rev().take(max / 3).collect::<Vec<_>>().into_iter().rev().collect();
    format!("{head}\n…[пропущено]…\n{tail}")
}

// ===================================================================== HTTP

/// Адрес в своей сети (Ollama, LM Studio): туда — напрямую, мимо системного прокси.
fn local_host(url: &str) -> bool {
    let host = url.split("://").nth(1).unwrap_or(url).split(['/', '?']).next().unwrap_or("");
    let host = host.rsplit_once(':').map(|(h, p)| if p.chars().all(|c| c.is_ascii_digit()) { h } else { host }).unwrap_or(host);
    let host = host.trim_start_matches('[').trim_end_matches(']').to_lowercase();
    host == "localhost"
        || host == "::1"
        || host.starts_with("127.")
        || host.starts_with("10.")
        || host.starts_with("192.168.")
        || host.ends_with(".local")
        || (host.starts_with("172.") && host.split('.').nth(1).and_then(|b| b.parse::<u8>().ok()).map(|b| (16..32).contains(&b)).unwrap_or(false))
}

fn agent(url: &str) -> &'static ureq::Agent {
    static PROXY: OnceLock<ureq::Agent> = OnceLock::new();
    static DIRECT: OnceLock<ureq::Agent> = OnceLock::new();
    let build = |proxy: bool| {
        ureq::AgentBuilder::new()
            .user_agent(crate::net::UA)
            .timeout_connect(Duration::from_secs(15))
            // локальные модели на слабом ПК думают долго
            .timeout_read(Duration::from_secs(600))
            .try_proxy_from_env(proxy)
            .build()
    };
    if local_host(url) {
        DIRECT.get_or_init(|| build(false))
    } else {
        PROXY.get_or_init(|| build(true))
    }
}

fn call(method: &str, url: &str, headers: &[(&str, String)], body: Option<&Value>) -> Result<Value> {
    let mut req = agent(url).request(method, url).set("Accept", "application/json");
    for (k, v) in headers {
        req = req.set(k, v);
    }
    let res = match body {
        Some(b) => req.send_json(b.clone()),
        None => req.call(),
    };
    match res {
        Ok(r) => r.into_json().map_err(|e| Error::Network(format!("ответ ИИ не разобран: {e}"))),
        Err(ureq::Error::Status(code, r)) => {
            let text = r.into_string().unwrap_or_default();
            let msg = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| {
                    v.pointer("/error/message")
                        .or_else(|| v.get("error"))
                        .or_else(|| v.get("message"))
                        .and_then(|m| m.as_str().map(str::to_string))
                })
                .unwrap_or_else(|| text.chars().take(300).collect());
            Err(Error::Network(format!("ИИ: HTTP {code}: {msg}")))
        }
        Err(e) => Err(Error::Network(format!("ИИ недоступен ({url}): {e}"))),
    }
}

fn post(url: &str, headers: &[(&str, String)], body: &Value) -> Result<Value> {
    call("POST", url, headers, Some(body))
}

fn auth_headers(s: &AiSettings) -> Vec<(&'static str, String)> {
    let key = s.api_key.trim().to_string();
    match s.provider {
        Provider::Ollama => vec![],
        Provider::OpenAi => {
            if key.is_empty() {
                vec![]
            } else {
                vec![("Authorization", format!("Bearer {key}"))]
            }
        }
        Provider::Anthropic => vec![("x-api-key", key), ("anthropic-version", "2023-06-01".into())],
        Provider::Gemini => vec![("x-goog-api-key", key)],
    }
}

/// Список моделей у провайдера (для выпадающего списка в настройках).
pub fn list_models(s: &AiSettings) -> Result<Vec<String>> {
    let base = s.url();
    let h = auth_headers(s);
    let mut out: Vec<String> = match s.provider {
        Provider::Ollama => call("GET", &format!("{base}/api/tags"), &h, None)?
            .get("models")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|m| m.get("name").and_then(Value::as_str).map(str::to_string)).collect())
            .unwrap_or_default(),
        Provider::OpenAi => call("GET", &format!("{base}/models"), &h, None)?
            .get("data")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|m| m.get("id").and_then(Value::as_str).map(str::to_string)).collect())
            .unwrap_or_default(),
        Provider::Anthropic => call("GET", &format!("{base}/v1/models?limit=100"), &h, None)?
            .get("data")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|m| m.get("id").and_then(Value::as_str).map(str::to_string)).collect())
            .unwrap_or_default(),
        Provider::Gemini => call("GET", &format!("{base}/models?pageSize=200"), &h, None)?
            .get("models")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter(|m| {
                        m.get("supportedGenerationMethods")
                            .and_then(Value::as_array)
                            .map(|v| v.iter().any(|x| x == "generateContent"))
                            .unwrap_or(true)
                    })
                    .filter_map(|m| m.get("name").and_then(Value::as_str).map(|n| n.trim_start_matches("models/").to_string()))
                    .collect()
            })
            .unwrap_or_default(),
    };
    out.sort();
    out.dedup();
    Ok(out)
}

// ===================================================================== форматы провайдеров

fn new_id(prefix: &str, i: usize) -> String {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("{prefix}_{:x}_{i}", t % 0xFFFF_FFFF)
}

fn args_obj(v: &Value) -> Value {
    match v {
        Value::Object(_) => v.clone(),
        // некоторые API отдают аргументы строкой JSON
        Value::String(s) => serde_json::from_str(s).unwrap_or_else(|_| json!({})),
        _ => json!({}),
    }
}

/// Один запрос к модели. `tools` пустой — модель без инструментов.
pub fn complete(s: &AiSettings, system: &str, msgs: &[Msg], tools: &[ToolDef]) -> Result<Reply> {
    match s.provider {
        Provider::Ollama => ollama(s, system, msgs, tools),
        Provider::OpenAi => openai(s, system, msgs, tools),
        Provider::Anthropic => anthropic(s, system, msgs, tools),
        Provider::Gemini => gemini(s, system, msgs, tools),
    }
}

fn fn_tools(tools: &[ToolDef]) -> Vec<Value> {
    tools
        .iter()
        .map(|t| json!({"type": "function", "function": {"name": t.name, "description": t.description, "parameters": t.params}}))
        .collect()
}

fn ollama(s: &AiSettings, system: &str, msgs: &[Msg], tools: &[ToolDef]) -> Result<Reply> {
    let mut m = vec![json!({"role": "system", "content": system})];
    for x in msgs {
        m.push(match x.role {
            Role::User => json!({"role": "user", "content": x.text}),
            Role::Assistant => {
                let calls: Vec<Value> = x.calls.iter().map(|c| json!({"function": {"name": c.name, "arguments": c.args}})).collect();
                if calls.is_empty() {
                    json!({"role": "assistant", "content": x.text})
                } else {
                    json!({"role": "assistant", "content": x.text, "tool_calls": calls})
                }
            }
            Role::Tool => json!({"role": "tool", "content": x.text, "tool_name": x.tool}),
        });
    }
    let mut body = json!({
        "model": s.model, "messages": m, "stream": false,
        // по умолчанию у Ollama контекст 2–4 тыс. токенов — логи туда не влезают
        "options": {"num_ctx": 16384}
    });
    if !tools.is_empty() {
        body["tools"] = Value::Array(fn_tools(tools));
    }
    let v = post(&format!("{}/api/chat", s.url()), &auth_headers(s), &body)?;
    let msg = v.get("message").cloned().unwrap_or_default();
    let calls = msg
        .get("tool_calls")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .enumerate()
                .filter_map(|(i, c)| {
                    let f = c.get("function")?;
                    Some(ToolCall { id: new_id("call", i), name: f.get("name")?.as_str()?.to_string(), args: args_obj(f.get("arguments").unwrap_or(&Value::Null)) })
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Reply { text: msg.get("content").and_then(Value::as_str).unwrap_or("").to_string(), calls, raw: None })
}

fn openai(s: &AiSettings, system: &str, msgs: &[Msg], tools: &[ToolDef]) -> Result<Reply> {
    let mut m = vec![json!({"role": "system", "content": system})];
    for x in msgs {
        m.push(match x.role {
            Role::User => json!({"role": "user", "content": x.text}),
            Role::Assistant => {
                let calls: Vec<Value> = x
                    .calls
                    .iter()
                    .map(|c| json!({"id": c.id, "type": "function", "function": {"name": c.name, "arguments": c.args.to_string()}}))
                    .collect();
                if calls.is_empty() {
                    json!({"role": "assistant", "content": x.text})
                } else {
                    json!({"role": "assistant", "content": if x.text.is_empty() { Value::Null } else { json!(x.text) }, "tool_calls": calls})
                }
            }
            Role::Tool => json!({"role": "tool", "tool_call_id": x.call_id, "content": x.text}),
        });
    }
    let mut body = json!({"model": s.model, "messages": m});
    if !tools.is_empty() {
        body["tools"] = Value::Array(fn_tools(tools));
    }
    let v = post(&format!("{}/chat/completions", s.url()), &auth_headers(s), &body)?;
    let msg = v.pointer("/choices/0/message").cloned().unwrap_or_default();
    let calls = msg
        .get("tool_calls")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .enumerate()
                .filter_map(|(i, c)| {
                    let f = c.get("function")?;
                    Some(ToolCall {
                        id: c.get("id").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| new_id("call", i)),
                        name: f.get("name")?.as_str()?.to_string(),
                        args: args_obj(f.get("arguments").unwrap_or(&Value::Null)),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Reply { text: msg.get("content").and_then(Value::as_str).unwrap_or("").to_string(), calls, raw: None })
}

fn anthropic(s: &AiSettings, system: &str, msgs: &[Msg], tools: &[ToolDef]) -> Result<Reply> {
    // результаты инструментов подряд идут одним сообщением пользователя
    let mut m: Vec<Value> = vec![];
    for x in msgs {
        match x.role {
            Role::User => m.push(json!({"role": "user", "content": x.text})),
            Role::Assistant => {
                let content = match &x.raw {
                    Some(raw) if raw.is_array() => raw.clone(),
                    _ => {
                        let mut c = vec![];
                        if !x.text.is_empty() {
                            c.push(json!({"type": "text", "text": x.text}));
                        }
                        for t in &x.calls {
                            c.push(json!({"type": "tool_use", "id": t.id, "name": t.name, "input": t.args}));
                        }
                        Value::Array(c)
                    }
                };
                m.push(json!({"role": "assistant", "content": content}));
            }
            Role::Tool => {
                let block = json!({"type": "tool_result", "tool_use_id": x.call_id, "content": x.text});
                let merged = m.last_mut().filter(|l| {
                    l["role"] == "user" && l["content"].as_array().map(|a| a.iter().all(|b| b["type"] == "tool_result")).unwrap_or(false)
                });
                match merged {
                    Some(l) => l["content"].as_array_mut().unwrap().push(block),
                    None => m.push(json!({"role": "user", "content": [block]})),
                }
            }
        }
    }
    let mut body = json!({"model": s.model, "max_tokens": 4096, "system": system, "messages": m});
    if !tools.is_empty() {
        body["tools"] = Value::Array(
            tools.iter().map(|t| json!({"name": t.name, "description": t.description, "input_schema": t.params})).collect(),
        );
    }
    let v = post(&format!("{}/v1/messages", s.url()), &auth_headers(s), &body)?;
    let content = v.get("content").cloned().unwrap_or(json!([]));
    let mut r = Reply { raw: Some(content.clone()), ..Default::default() };
    for b in content.as_array().into_iter().flatten() {
        match b.get("type").and_then(Value::as_str) {
            Some("text") => r.text.push_str(b.get("text").and_then(Value::as_str).unwrap_or("")),
            Some("tool_use") => r.calls.push(ToolCall {
                id: b.get("id").and_then(Value::as_str).unwrap_or("").to_string(),
                name: b.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
                args: args_obj(b.get("input").unwrap_or(&Value::Null)),
            }),
            _ => {}
        }
    }
    Ok(r)
}

fn gemini(s: &AiSettings, system: &str, msgs: &[Msg], tools: &[ToolDef]) -> Result<Reply> {
    let mut contents: Vec<Value> = vec![];
    for x in msgs {
        match x.role {
            Role::User => contents.push(json!({"role": "user", "parts": [{"text": x.text}]})),
            Role::Assistant => {
                let parts = match &x.raw {
                    Some(raw) if raw.is_array() => raw.clone(),
                    _ => {
                        let mut p = vec![];
                        if !x.text.is_empty() {
                            p.push(json!({"text": x.text}));
                        }
                        for t in &x.calls {
                            p.push(json!({"functionCall": {"name": t.name, "args": t.args}}));
                        }
                        Value::Array(p)
                    }
                };
                contents.push(json!({"role": "model", "parts": parts}));
            }
            Role::Tool => {
                let mut fr = json!({"name": x.tool, "response": {"result": x.text}});
                if !x.call_id.starts_with("gem_") {
                    fr["id"] = json!(x.call_id);
                }
                let part = json!({"functionResponse": fr});
                let merged = contents.last_mut().filter(|l| {
                    l["role"] == "user" && l["parts"].as_array().map(|a| a.iter().all(|p| p.get("functionResponse").is_some())).unwrap_or(false)
                });
                match merged {
                    Some(l) => l["parts"].as_array_mut().unwrap().push(part),
                    None => contents.push(json!({"role": "user", "parts": [part]})),
                }
            }
        }
    }
    let mut body = json!({"systemInstruction": {"parts": [{"text": system}]}, "contents": contents});
    if !tools.is_empty() {
        let decls: Vec<Value> = tools
            .iter()
            .map(|t| {
                // у Gemini пустой объект параметров не принимается — тогда без параметров
                let empty = t.params["properties"].as_object().map(|o| o.is_empty()).unwrap_or(true);
                if empty {
                    json!({"name": t.name, "description": t.description})
                } else {
                    json!({"name": t.name, "description": t.description, "parameters": t.params})
                }
            })
            .collect();
        body["tools"] = json!([{"functionDeclarations": decls}]);
    }
    let model = s.model.trim().trim_start_matches("models/");
    let v = post(&format!("{}/models/{model}:generateContent", s.url()), &auth_headers(s), &body)?;
    let parts = v.pointer("/candidates/0/content/parts").cloned().unwrap_or(json!([]));
    let mut r = Reply { raw: Some(parts.clone()), ..Default::default() };
    for (i, p) in parts.as_array().into_iter().flatten().enumerate() {
        if p.get("thought").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        if let Some(t) = p.get("text").and_then(Value::as_str) {
            r.text.push_str(t);
        }
        if let Some(fc) = p.get("functionCall") {
            r.calls.push(ToolCall {
                id: fc.get("id").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| new_id("gem", i)),
                name: fc.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
                args: args_obj(fc.get("args").unwrap_or(&Value::Null)),
            });
        }
    }
    if r.text.is_empty() && r.calls.is_empty() {
        if let Some(reason) = v.pointer("/candidates/0/finishReason").and_then(Value::as_str) {
            if reason != "STOP" {
                return Err(Error::Other(format!("Gemini не ответил: {reason}")));
            }
        }
    }
    Ok(r)
}

/// Модель/сервер не умеет инструменты? (Ollama: «does not support tools»)
fn tools_unsupported(e: &Error) -> bool {
    let s = e.to_string().to_lowercase();
    s.contains("does not support tools")
        || s.contains("tools are not supported")
        || s.contains("tool use is not supported")
        || s.contains("function calling is not enabled")
        || (s.contains("http 400") && s.contains("tools") && (s.contains("not support") || s.contains("unsupported")))
}

// ===================================================================== диалог

/// Что показать в чате.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ViewItem {
    /// user / assistant / step / action / error
    pub kind: String,
    pub text: String,
    /// Для action: pending / done / declined / failed
    #[serde(default)]
    pub status: String,
    /// Для action: результат выполнения
    #[serde(default)]
    pub detail: String,
}

/// Изменение, которое ждёт решения пользователя.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Pending {
    pub call: ToolCall,
    /// Понятное описание: «server.properties: online-mode = false»
    pub summary: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Session {
    pub provider: Option<Provider>,
    pub model: String,
    pub history: Vec<Msg>,
    pub view: Vec<ViewItem>,
    /// Изменения из последнего ответа модели, ещё не решённые (первое показывается)
    pub queue: Vec<Pending>,
    /// Модель не умеет инструменты — общаемся без них
    pub no_tools: bool,
}

impl Session {
    pub fn pending(&self) -> Option<&Pending> {
        self.queue.first()
    }

    fn view(&mut self, kind: &str, text: impl Into<String>) {
        self.view.push(ViewItem { kind: kind.into(), text: text.into(), status: String::new(), detail: String::new() });
    }
}

/// То, что делает менеджер по просьбе модели.
pub trait Host {
    /// Выполнить инструмент чтения
    fn read(&self, call: &ToolCall) -> Result<String>;
    /// Проверить и описать изменение (без выполнения)
    fn describe(&self, call: &ToolCall) -> Result<String>;
    /// Выполнить подтверждённое изменение
    fn write(&self, call: &ToolCall) -> Result<String>;
    /// Короткая строка «что сейчас делаю» для интерфейса
    fn progress(&self, text: &str);
    fn cancelled(&self) -> bool {
        false
    }
}

/// Подпись шага в чате: «Читаю server.properties»
pub fn step_label(call: &ToolCall, en: bool) -> String {
    let a = |k: &str| call.args.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let (ru, enl) = match call.name.as_str() {
        "server_overview" => ("Смотрю общие сведения о сервере".to_string(), "Looking at the server overview".to_string()),
        "read_server_properties" => ("Читаю server.properties".into(), "Reading server.properties".into()),
        "console_tail" => ("Читаю консоль".into(), "Reading the console".into()),
        "search_logs" => (format!("Ищу в логах «{}»", a("query")), format!("Searching logs for “{}”", a("query"))),
        "analyze_crash" => ("Разбираю краш-репорт и ошибки".into(), "Analyzing the crash report and errors".into()),
        "preflight_checks" => ("Проверяю готовность к запуску".into(), "Running pre-launch checks".into()),
        "list_mods" => ("Смотрю список модов".into(), "Looking at the mod list".into()),
        "list_config_files" => ("Смотрю, какие есть конфиги".into(), "Listing config files".into()),
        "read_config_file" => (format!("Читаю {}", a("path")), format!("Reading {}", a("path"))),
        "player_lists" => ("Смотрю игроков, вайтлист и баны".into(), "Looking at players, whitelist and bans".into()),
        "network_info" => ("Проверяю сеть и порт".into(), "Checking network and port".into()),
        other => (format!("Инструмент {other}"), format!("Tool {other}")),
    };
    if en {
        enl
    } else {
        ru
    }
}

/// Задать вопрос: добавить его в историю и думать, пока не будет ответа
/// или пока модель не предложит изменение (тогда — ждать решения пользователя).
pub fn ask(s: &AiSettings, system: &str, sess: &mut Session, host: &dyn Host, question: &str, en: bool) -> Result<()> {
    if sess.provider != Some(s.provider) || sess.model != s.model {
        // другой провайдер — формат истории другой, начинаем заново
        if !sess.history.is_empty() {
            sess.history.clear();
            sess.queue.clear();
        }
        sess.provider = Some(s.provider);
        sess.model = s.model.clone();
        sess.no_tools = false;
    }
    sess.queue.clear();
    sess.history.push(Msg::user(question));
    sess.view("user", question);
    run(s, system, sess, host, en)
}

/// Решение пользователя по первому изменению из очереди.
pub fn decide(s: &AiSettings, system: &str, sess: &mut Session, host: &dyn Host, approve: bool, en: bool) -> Result<()> {
    if sess.queue.is_empty() {
        return Err(Error::Other("нет изменений, ждущих подтверждения".into()));
    }
    let p = sess.queue.remove(0);
    let (status, result) = if approve {
        host.progress(&p.summary);
        match host.write(&p.call) {
            Ok(r) => ("done", r),
            Err(e) => ("failed", format!("Ошибка: {e}")),
        }
    } else {
        ("declined", "The user declined this change. Do not retry it; suggest what they can do instead if needed.".to_string())
    };
    if let Some(v) = sess.view.iter_mut().rev().find(|v| v.kind == "action" && v.status == "pending") {
        v.status = status.into();
        v.detail = if approve { result.chars().take(400).collect() } else { String::new() };
    }
    sess.history.push(Msg::tool_result(&p.call, result));
    if !sess.queue.is_empty() {
        let next = sess.queue[0].summary.clone();
        sess.view.push(ViewItem { kind: "action".into(), text: next, status: "pending".into(), detail: String::new() });
        return Ok(());
    }
    run(s, system, sess, host, en)
}

fn run(s: &AiSettings, system: &str, sess: &mut Session, host: &dyn Host, en: bool) -> Result<()> {
    let all = tools();
    let usable: Vec<ToolDef> = all.into_iter().filter(|t| !t.write || s.allow_actions).collect();
    let steps = s.max_steps.clamp(2, 30);
    for step in 0..steps {
        if host.cancelled() {
            sess.view("error", if en { "Stopped" } else { "Остановлено" });
            return Ok(());
        }
        host.progress(if en { "Thinking…" } else { "Думаю…" });
        // на последнем шаге — без инструментов, чтобы модель точно ответила
        let last = step + 1 == steps;
        let list: &[ToolDef] = if sess.no_tools || last { &[] } else { &usable };
        let reply = match complete(s, system, &sess.history, list) {
            Ok(r) => r,
            Err(e) if !list.is_empty() && tools_unsupported(&e) => {
                sess.no_tools = true;
                sess.view("step", if en { "This model can't use tools — answering from the summary only" } else { "Модель не умеет пользоваться инструментами — отвечаю по краткой сводке" });
                complete(s, system, &sess.history, &[])?
            }
            Err(e) => return Err(e),
        };
        let calls: Vec<ToolCall> = reply.calls.iter().filter(|c| usable.iter().any(|t| t.name == c.name)).cloned().collect();
        let unknown: Vec<ToolCall> = reply.calls.iter().filter(|c| !usable.iter().any(|t| t.name == c.name)).cloned().collect();
        sess.history.push(Msg { role: Role::Assistant, text: reply.text.clone(), calls: reply.calls.clone(), call_id: String::new(), tool: String::new(), raw: reply.raw.clone() });
        if reply.calls.is_empty() {
            let text = reply.text.trim();
            sess.view("assistant", if text.is_empty() { if en { "(empty answer)" } else { "(пустой ответ)" } } else { text });
            return Ok(());
        }
        if !reply.text.trim().is_empty() {
            sess.view("assistant", reply.text.trim());
        }
        for c in &unknown {
            sess.history.push(Msg::tool_result(c, format!("Unknown tool '{}'. Available: {}", c.name, usable.iter().map(|t| t.name).collect::<Vec<_>>().join(", "))));
        }
        let mut writes = vec![];
        for c in &calls {
            let def = usable.iter().find(|t| t.name == c.name).unwrap();
            if def.write {
                match host.describe(c) {
                    Ok(summary) => writes.push(Pending { call: c.clone(), summary }),
                    Err(e) => sess.history.push(Msg::tool_result(c, format!("Cannot do this: {e}"))),
                }
                continue;
            }
            let label = step_label(c, en);
            host.progress(&label);
            sess.view("step", label);
            let out = match host.read(c) {
                Ok(t) => t,
                Err(e) => format!("Error: {e}"),
            };
            let out = if s.redact { redact(&out) } else { out };
            sess.history.push(Msg::tool_result(c, clip(&out, 12_000)));
        }
        if !writes.is_empty() {
            sess.view.push(ViewItem { kind: "action".into(), text: writes[0].summary.clone(), status: "pending".into(), detail: String::new() });
            sess.queue = writes;
            return Ok(());
        }
    }
    Ok(())
}

/// Системная подсказка: кто такой Proot и краткая сводка о сервере.
pub fn system_prompt(snapshot: &str, en: bool, can_act: bool, tools_on: bool) -> String {
    let lang = if en { "English" } else { "Russian (по-русски)" };
    let act = if can_act {
        "If a change would fix the problem, propose it with a change tool (set_server_property, set_config_value, run_console_command, set_mod_enabled, server_control). The manager will show it to the user and apply it only after they click Apply — so do not ask for permission in text, just call the tool, and explain in one sentence why."
    } else {
        "You may not change anything: tell the user exactly what to change and where (tab and setting in the manager, or file and key)."
    };
    let tools_txt = if tools_on {
        "Use the read tools to check facts before answering — do not guess setting values or versions. Read only what you need."
    } else {
        "You have no tools: answer from the summary below and say what the user should check if it is not enough."
    };
    format!(
        "You are Proot, the assistant built into ProtoCore-MCS-Manager, a Minecraft server manager for Windows. \
You help the server owner understand and fix their server: why players can't join, crashes, lag, mods, configs.\n\
Answer in {lang}. Be short and concrete, explain like to a beginner, no filler. Use simple Markdown (bold, lists, `code`).\n\
{tools_txt}\n{act}\n\
Known facts: online-mode=true means only licensed (paid) Minecraft accounts can join; players from 'pirate'/offline launchers get 'Failed to verify username' or 'Invalid session'. \
white-list=true means only whitelisted players can join. A client must use the same Minecraft version (and the same mods on modded servers). \
Mods marked client-only must not be on the server. The manager tabs are: Console, Players, Network, Diagnostics, Mods/Plugins, Snapshots, Reports, Schedule, Optimize, Launch, Configs.\n\n\
Current server summary (may be slightly outdated, tools give fresh data):\n{snapshot}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts() {
        let t = "Steve[/93.184.216.34:51234] logged in\nlocal 192.168.1.5 ok\nrcon.password=hunter2\nmanagement-server-secret = abc";
        let r = redact(t);
        assert!(r.contains("93.x.x.x"), "{r}");
        assert!(r.contains("192.168.1.5"));
        assert!(r.contains("rcon.password=***"), "{r}");
        assert!(r.contains("management-server-secret = ***"), "{r}");
        assert!(!r.contains("hunter2"));
    }

    #[test]
    fn clipping() {
        let long = "a".repeat(100);
        assert_eq!(clip(&long, 200), long);
        assert!(clip(&long, 30).contains("пропущено"));
    }

    #[test]
    fn unsupported_detect() {
        assert!(tools_unsupported(&Error::Network("ИИ: HTTP 400: registry.ollama.ai/library/gemma2:latest does not support tools".into())));
        assert!(!tools_unsupported(&Error::Network("ИИ: HTTP 401: invalid key".into())));
        assert!(!tools_unsupported(&Error::Network("ИИ: HTTP 405: proxy only accepts CONNECT; a tool configured with HTTP_PROXY is not supported".into())));
        assert!(local_host("http://localhost:11434"));
        assert!(local_host("http://192.168.1.10:1234/v1"));
        assert!(local_host("http://[::1]:11434"));
        assert!(!local_host("https://api.openai.com/v1"));
    }
}

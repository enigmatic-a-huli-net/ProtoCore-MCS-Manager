//! Прогон диалога Proot против имитации API: cargo run --example proot_mock -- <url> <provider> <model> <key>
use pcm_core::ai::*;

struct Fake;
impl Host for Fake {
    fn read(&self, c: &ToolCall) -> pcm_core::Result<String> {
        Ok(match c.name.as_str() {
            "read_server_properties" => "online-mode=true\nwhite-list=false\nrcon.password=secret123".into(),
            _ => "nothing".into(),
        })
    }
    fn describe(&self, c: &ToolCall) -> pcm_core::Result<String> {
        Ok(format!("server.properties: {} = {}", c.args["key"].as_str().unwrap_or(""), c.args["value"].as_str().unwrap_or("")))
    }
    fn write(&self, _c: &ToolCall) -> pcm_core::Result<String> {
        Ok("done".into())
    }
    fn progress(&self, _t: &str) {}
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let provider = match a[2].as_str() {
        "ollama" => Provider::Ollama,
        "openai" => Provider::OpenAi,
        "anthropic" => Provider::Anthropic,
        _ => Provider::Gemini,
    };
    let s = AiSettings { enabled: true, provider, base_url: a[1].clone(), model: a[3].clone(), api_key: a.get(4).cloned().unwrap_or_default(), ..Default::default() };
    println!("models: {:?}", list_models(&s).map_err(|e| e.to_string()));
    let sys = system_prompt("core: Paper 1.21.4", false, true, true);
    let mut sess = Session::default();
    let r = ask(&s, &sys, &mut sess, &Fake, "почему я не могу зайти?", false);
    println!("ask: {r:?}; pending: {:?}", sess.pending().map(|p| p.summary.clone()));
    if sess.pending().is_some() {
        let r = decide(&s, &sys, &mut sess, &Fake, true, false);
        println!("decide: {r:?}");
    }
    for v in &sess.view {
        println!("  [{}{}] {}", v.kind, if v.status.is_empty() { String::new() } else { format!("/{}", v.status) }, v.text);
    }
    let leaked = serde_json::to_string(&sess.history).unwrap().contains("secret123");
    println!("secret leaked: {leaked}");
}

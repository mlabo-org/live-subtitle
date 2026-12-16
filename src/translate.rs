//! Translation backends: the built-in llama.cpp server, a local Ollama server, long-lived Claude CLI sessions,
//! or a Codex App Server.

use crate::app_shell_foundation::AppShellLanguage;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::process::ChildStdout;
use std::sync::mpsc::Receiver;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

/// Claude models offered in the window: an explicit version, a short label in Japanese and in English. Aliases
/// such as "haiku" are avoided because the version they point at changes with the CLI.
pub const CLAUDE_MODELS: [(&str, &str, &str); 4] = [
    ("claude-haiku-5-5", "Haiku 5.5（最速・約0.7秒）", "Haiku 5.5 (fastest, ~0.7 s)"),
    ("claude-sonnet-5-5", "Sonnet 5.5（自然・約1.7秒）", "Sonnet 5.5 (natural, ~1.7 s)"),
    ("claude-opus-5-5", "Opus 5.5（自然・約2秒）", "Opus 5.5 (natural, ~2 s)"),
    ("claude-fable-5-1", "Fable 5.1（高品質・約0.8秒）", "Fable 5.1 (high quality, ~0.8 s)"),
];

/// Settings saved by earlier builds stored an alias or the retired Haiku 4.5 default; this returns the explicit
/// model that now stands in for it.
pub fn explicit_claude_model(stored: &str) -> String {
    match stored {
        "haiku" | "claude-haiku-4-5-20251001" => CLAUDE_MODELS[0].0,
        "sonnet" => CLAUDE_MODELS[1].0,
        "opus" => CLAUDE_MODELS[2].0,
        other => other,
    }
    .to_string()
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Engine {
    Ollama,
    /// The llama.cpp server shipped inside the app (`builtin.rs`). The default: it needs no other app.
    Builtin,
    Claude,
    Codex,
    Off,
}

impl Engine {
    pub fn label(self, language: AppShellLanguage) -> &'static str {
        let english = language == AppShellLanguage::English;
        match self {
            Engine::Ollama if english => "Ollama (local, fast)",
            Engine::Ollama => "Ollama（ローカル・速い）",
            Engine::Builtin if english => "Built-in (local, nothing else to install)",
            Engine::Builtin => "内蔵（ローカル・追加アプリ不要）",
            Engine::Claude if english => "Claude (high quality)",
            Engine::Claude => "Claude（高品質）",
            Engine::Codex if english => "Codex (ChatGPT account)",
            Engine::Codex => "Codex（ChatGPT アカウント）",
            Engine::Off if english => "Off (original only)",
            Engine::Off => "翻訳しない（原文のみ）",
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TranslateSettings {
    pub engine: Engine,
    pub ollama_model: String,
    /// A GGUF file the user chose for the built-in engine; `None` means the recommended model.
    pub builtin_model: Option<PathBuf>,
    /// Additional folders to scan for GGUF models for the built-in engine (user-configurable, multiple allowed).
    pub builtin_model_dirs: Vec<PathBuf>,
    pub claude_model: String,
    /// A model id from Codex's `model/list`. The default is a light model: translation takes seconds with any
    /// of them, and the heavier ones take longer.
    pub codex_model: String,
    /// Reasoning effort for Codex; empty means the model's own default (chosen as "既定" in the window).
    pub codex_effort: String,
    /// The code of the language to translate into, one of `TARGETS`.
    pub target: String,
}

impl Default for TranslateSettings {
    fn default() -> Self {
        Self {
            engine: Engine::Builtin,
            ollama_model: "gemma4:26b-mlx".into(),
            builtin_model: None,
            builtin_model_dirs: Vec::new(),
            claude_model: CLAUDE_MODELS[0].0.into(),
            codex_model: "gpt-5.6-luna".into(),
            codex_effort: "low".into(),
            target: "ja".into(),
        }
    }
}

/// A language subtitles can be translated into.
pub struct Target {
    /// The code whisper reports for speech in this language, so speech already in it is left untranslated.
    pub code: &'static str,
    /// The language's English name, as the prompts call it.
    name: &'static str,
    /// The window's labels in Japanese and in English; each carries the language's own name, so someone who
    /// reads neither can still find theirs.
    pub ja: &'static str,
    pub en: &'static str,
    /// How a sentence must end, when the general rule is not enough (a model left out 。 without being told).
    sentence_end: Option<&'static str>,
}

/// The languages offered as the translation target. Scripts that egui cannot lay out (Arabic, Hebrew, the
/// Indic scripts) are left out: their letters would show disconnected or out of order.
pub const TARGETS: [Target; 13] = [
    Target {
        code: "ja",
        name: "Japanese",
        ja: "日本語",
        en: "Japanese (日本語)",
        sentence_end: Some("End each sentence with 。 or ？, never with an ellipsis (… or ...), 〜, or a dangling connective"),
    },
    Target { code: "en", name: "English", ja: "英語（English）", en: "English", sentence_end: None },
    Target {
        code: "zh",
        name: "Simplified Chinese",
        ja: "中国語・簡体字（简体中文）",
        en: "Chinese, Simplified (简体中文)",
        sentence_end: Some("End each sentence with 。 or ？, never with an ellipsis (… or ...) or a dangling connective"),
    },
    Target { code: "ko", name: "Korean", ja: "韓国語（한국어）", en: "Korean (한국어)", sentence_end: None },
    Target { code: "th", name: "Thai", ja: "タイ語（ไทย）", en: "Thai (ไทย)", sentence_end: None },
    Target { code: "vi", name: "Vietnamese", ja: "ベトナム語（Tiếng Việt）", en: "Vietnamese (Tiếng Việt)", sentence_end: None },
    Target { code: "id", name: "Indonesian", ja: "インドネシア語（Bahasa Indonesia）", en: "Indonesian (Bahasa Indonesia)", sentence_end: None },
    Target { code: "es", name: "Spanish", ja: "スペイン語（Español）", en: "Spanish (Español)", sentence_end: None },
    Target { code: "fr", name: "French", ja: "フランス語（Français）", en: "French (Français)", sentence_end: None },
    Target { code: "de", name: "German", ja: "ドイツ語（Deutsch）", en: "German (Deutsch)", sentence_end: None },
    Target { code: "it", name: "Italian", ja: "イタリア語（Italiano）", en: "Italian (Italiano)", sentence_end: None },
    Target { code: "pt", name: "Portuguese", ja: "ポルトガル語（Português）", en: "Portuguese (Português)", sentence_end: None },
    Target { code: "ru", name: "Russian", ja: "ロシア語（Русский）", en: "Russian (Русский)", sentence_end: None },
];

/// The target with this code. Settings store a code from `TARGETS` (settings saved before the choice existed get
/// Japanese, the only target then); an unknown code is read as Japanese too.
pub fn target(code: &str) -> &'static Target {
    TARGETS.iter().find(|t| t.code == code).unwrap_or(&TARGETS[0])
}

/// How the text to translate reads and how its translation should read, shared by every engine's prompt. The
/// text is transcribed talk, so a word-for-word translation keeps its fillers and the source's clause order.
fn speech_style(target: &Target) -> String {
    let name = target.name;
    let sentence_end = target.sentence_end.map_or_else(
        || format!("End each sentence the way written {name} does, never with an ellipsis (… or ...) or a dangling connective"),
        str::to_string,
    );
    format!(
        "The text is a speech-recognition transcript of spontaneous talk. Translate it into clear, natural {name} \
subtitles that read easily at a glance. Drop filler words (like, you know, kind of, I mean) and false starts, but keep \
every point the speaker makes, and order the clauses the way natural {name} would instead of following the source \
word order. {sentence_end}; if the text breaks off, translate only what it says. The transcript may contain misheard \
words; where the context makes the intended word clear, translate what was meant."
    )
}

/// System prompt of the long-lived Claude and Codex sessions, where each message is one subtitle line. A
/// session keeps the prompt it was started with, so a session for another target must not be reused.
pub fn subtitle_prompt(target_code: &str) -> String {
    let target = target(target_code);
    let name = target.name;
    format!(
        "You are a live subtitle translator. Every user message is one subtitle line written as \
`[source-language-code] text`, sometimes after a `Context` list of preceding lines. Reply with only the {name} \
translation of the `[code] text` line: no notes, no quotation marks, no language tag; never translate the context lines. \
{} Keep proper nouns recognizable. If the text is already {name}, repeat it unchanged. Earlier messages are \
earlier subtitle lines; use them for context only.",
        speech_style(target)
    )
}

/// One subtitle line as the long-lived Claude and Codex sessions are sent it (the form `subtitle_prompt` describes).
/// The preceding lines travel with it because several sessions share the work and none has seen every line.
pub fn subtitle_message(context: &[String], lang: &str, text: &str) -> String {
    let mut message = String::new();
    if !context.is_empty() {
        message.push_str("Context (preceding lines, do not translate):\n");
        for line in context {
            message.push_str(&format!("- {line}\n"));
        }
        message.push_str("Translate this line:\n");
    }
    message.push_str(&format!("[{lang}] {text}"));
    message
}

/// Reads a child's stdout line by line on its own thread so callers can wait with a timeout.
pub fn spawn_line_reader(stdout: ChildStdout) -> Receiver<String> {
    use std::io::{BufRead, BufReader};
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    rx
}

/// How long a subtitle may wait for a free translator before it is shown untranslated, so the
/// subtitles never fall further and further behind the speech.
pub const QUEUE_LIMIT: Duration = Duration::from_secs(10);

/// Locks `mutex`, giving up with a "can't keep up" error after `QUEUE_LIMIT`.
pub fn lock_within<T>(mutex: &Mutex<T>, wait: Duration) -> Result<MutexGuard<'_, T>, String> {
    let deadline = Instant::now() + wait;
    loop {
        match mutex.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(TryLockError::Poisoned(_)) => return Err("翻訳の状態が壊れた".into()),
            Err(TryLockError::WouldBlock) if Instant::now() > deadline => return Err("翻訳が追いつかない".into()),
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(15)),
        }
    }
}

/// Stops the long-lived Claude and Codex processes and the built-in engine's server.
pub fn shutdown() {
    crate::builtin::stop();
    crate::claude::shutdown();
    crate::codex::shutdown();
}

pub(crate) fn system_prompt(target_code: &str, lang: &str, context: &[String]) -> String {
    let target = target(target_code);
    let name = target.name;
    let mut p = format!(
        "You are a live subtitle translator. Translate the user's text into {name}. {} Output only the {name} \
translation, with no notes or quotation marks. Keep proper nouns recognizable. If the text is already {name}, output it \
unchanged.\nSource language code: {lang}.",
        speech_style(target)
    );
    if !context.is_empty() {
        p.push_str("\nPrevious lines, for context only (do not translate them):\n");
        for c in context {
            p.push_str("- ");
            p.push_str(c);
            p.push('\n');
        }
    }
    p
}

pub fn translate(
    settings: &TranslateSettings,
    text: &str,
    lang: &str,
    context: &[String],
) -> Result<String, String> {
    let t = settings;
    let out = match t.engine {
        Engine::Ollama => ollama(&t.ollama_model, &system_prompt(&t.target, lang, context), text)?,
        Engine::Builtin => crate::builtin::translate(
            t.builtin_model.as_deref(),
            &t.builtin_model_dirs,
            &system_prompt(&t.target, lang, context),
            text,
        )?,
        Engine::Claude => crate::claude::translate(&t.claude_model, &t.target, context, lang, text)?,
        Engine::Codex => crate::codex::translate(&t.codex_model, &t.codex_effort, &t.target, context, lang, text)?,
        Engine::Off => return Ok(text.to_string()),
    };
    let out = single_line(&out);
    if out.is_empty() {
        Err("翻訳結果が空".into())
    } else {
        Ok(out)
    }
}

/// A model sometimes answers one sentence per line. A subtitle is one run of text (the band shows two rows,
/// so a reply of five short lines would lose three), so the lines are joined.
fn single_line(reply: &str) -> String {
    reply.lines().map(str::trim).filter(|line| !line.is_empty()).collect::<Vec<_>>().join(" ")
}

/// Gets the engine ready so the first subtitle is not slowed by a cold start: Ollama and the built-in engine
/// load their model, Codex runs one turn, and a new Claude session greets the model by itself, so it only has
/// to be started. The built-in engine reports why it cannot start (no model yet, no server binary); the others
/// show their trouble on the first line they translate.
pub fn warm_up(settings: &TranslateSettings) -> Result<(), String> {
    match settings.engine {
        Engine::Claude => {
            let _ = crate::claude::warm_up(&settings.claude_model, &settings.target);
        }
        Engine::Ollama => {
            let _loading = OLLAMA_LOADING.lock();
            let _ = ollama_request(&settings.ollama_model, &system_prompt(&settings.target, "en", &[]), "Hello.");
        }
        Engine::Builtin => {
            crate::builtin::warm_up(
                settings.builtin_model.as_deref(),
                &settings.builtin_model_dirs,
                &system_prompt(&settings.target, "en", &[]),
            )?;
        }
        Engine::Codex => {
            let _ = translate(settings, "Hello.", "en", &[]);
        }
        Engine::Off => {}
    }
    Ok(())
}

fn ollama_host() -> String {
    std::env::var("OLLAMA_HOST")
        .ok()
        .map(|h| if h.starts_with("http") { h } else { format!("http://{h}") })
        .unwrap_or_else(|| "http://127.0.0.1:11434".into())
}

fn ollama_agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .build()
        .into()
}

/// Set while the app is shutting down: Ollama must not be asked for anything that would load a model again.
static OLLAMA_CLOSED: AtomicBool = AtomicBool::new(false);

pub fn close_ollama() {
    OLLAMA_CLOSED.store(true, Ordering::SeqCst);
}

/// Held while the warm-up loads the model (about 13 s), so lines heard meanwhile wait for the load instead of
/// being given up after `QUEUE_LIMIT`.
static OLLAMA_LOADING: Mutex<()> = Mutex::new(());

/// Ollama is asked for one line at a time. Without this the server would queue every line, however late.
static OLLAMA_TURN: Mutex<()> = Mutex::new(());

/// Translates one line, giving up when the lines ahead of it take longer than `QUEUE_LIMIT`.
fn ollama(model: &str, system: &str, text: &str) -> Result<String, String> {
    drop(OLLAMA_LOADING.lock());
    let _turn = lock_within(&OLLAMA_TURN, QUEUE_LIMIT)?;
    ollama_request(model, system, text)
}

/// Whether this app has asked Ollama for a translation since Ollama's models were last unloaded: only then
/// may a model of ours be in its memory, and only then is that memory freed when the app ends.
static OLLAMA_USED: AtomicBool = AtomicBool::new(false);

fn ollama_request(model: &str, system: &str, text: &str) -> Result<String, String> {
    if OLLAMA_CLOSED.load(Ordering::SeqCst) {
        return Err("終了処理中".into());
    }
    OLLAMA_USED.store(true, Ordering::SeqCst);
    let body = serde_json::json!({
        "model": model,
        "stream": false,
        "think": false,
        "keep_alive": "30m",
        "options": { "temperature": 0, "num_predict": 400 },
        "messages": [
            { "role": "system", "content": system },
            { "role": "user", "content": text },
        ],
    });
    let mut resp = ollama_agent(Duration::from_secs(90))
        .post(&format!("{}/api/chat", ollama_host()))
        .send_json(&body)
        .map_err(|e| format!("Ollama に接続できない: {e}"))?;
    let v: serde_json::Value = resp.body_mut().read_json().map_err(|e| e.to_string())?;
    v["message"]["content"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("Ollama の応答が不正: {v}"))
}

pub fn ollama_models() -> Vec<String> {
    let Ok(mut resp) = ollama_agent(Duration::from_secs(3)).get(&format!("{}/api/tags", ollama_host())).call() else {
        return Vec::new();
    };
    let Ok(v) = resp.body_mut().read_json::<serde_json::Value>() else {
        return Vec::new();
    };
    v["models"]
        .as_array()
        .map(|a| a.iter().filter_map(|m| m["name"].as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

/// The models Ollama holds in memory right now. `None` means no server is listening: nothing is loaded,
/// and an idle server is never started just to ask.
fn loaded_models(agent: &ureq::Agent, host: &str) -> Result<Option<Vec<String>>, String> {
    let mut response = match agent.get(&format!("{host}/api/ps")).call() {
        Ok(response) => response,
        Err(ureq::Error::ConnectionFailed | ureq::Error::Io(_)) => return Ok(None),
        Err(e) => return Err(format!("Ollama の状態を取れない: {e}")),
    };
    if !response.status().is_success() {
        return Err(format!("Ollama の状態を取れない: {}", response.status()));
    }
    let value: serde_json::Value = response.body_mut().read_json().map_err(|e| e.to_string())?;
    let mut names: Vec<String> = Vec::new();
    for model in value["models"].as_array().into_iter().flatten() {
        if let Some(name) = model["name"].as_str() {
            if !names.iter().any(|n| n == name) {
                names.push(name.to_string());
            }
        }
    }
    Ok(Some(names))
}

/// Unloads every model Ollama holds in memory, including ones other apps loaded, and returns how many.
///
/// Each loaded model gets `keep_alive: 0` (Ollama's way to unload it), then `/api/ps` is polled until they
/// are gone. A model somebody else loads in the meantime is reported instead of being chased.
pub fn ollama_unload_all() -> Result<usize, String> {
    OLLAMA_USED.store(false, Ordering::SeqCst);
    unload_all_at(&ollama_host())
}

/// Frees Ollama's memory when the app ends, if the app used Ollama. Someone who translates with another engine
/// and keeps Ollama for other work must not find its models unloaded because this app was closed.
pub fn ollama_unload_if_used() -> Result<usize, String> {
    if OLLAMA_USED.load(Ordering::SeqCst) {
        ollama_unload_all()
    } else {
        Ok(0)
    }
}

/// An agent that hands back error statuses as responses, so the server's own reason can be shown.
fn lenient_agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(timeout)).http_status_as_error(false).build().into()
}

fn unload_all_at(host: &str) -> Result<usize, String> {
    let agent = lenient_agent(Duration::from_secs(10));
    let Some(loaded) = loaded_models(&agent, host)? else {
        return Ok(0);
    };
    if loaded.is_empty() {
        return Ok(0);
    }
    let mut failures = Vec::new();
    for model in &loaded {
        let body = serde_json::json!({ "model": model, "keep_alive": 0, "stream": false });
        let outcome = agent.post(&format!("{host}/api/generate")).send_json(&body).map_err(|e| e.to_string()).and_then(|mut r| {
            let status = r.status();
            let reply = r.body_mut().read_json::<serde_json::Value>().unwrap_or_default();
            if !status.is_success() {
                return Err(format!("{status}: {}", reply["error"].as_str().unwrap_or("不明なエラー")));
            }
            if reply["done"].as_bool() == Some(true) {
                Ok(())
            } else {
                Err("解放が受け付けられなかった".to_string())
            }
        });
        if let Err(e) = outcome {
            failures.push(format!("{model}: {e}"));
        }
    }
    if !failures.is_empty() {
        return Err(format!("解放できなかったモデルがある: {}", failures.join("; ")));
    }
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let running = loaded_models(&agent, host)?.unwrap_or_default();
        if running.is_empty() {
            return Ok(loaded.len());
        }
        if running.iter().all(|name| !loaded.contains(name)) {
            return Err(format!("解放中に別のモデルが読み込まれた: {}", running.join(", ")));
        }
        if Instant::now() > deadline {
            return Err("モデルの解放が 30 秒で終わらなかった".into());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

#[cfg(test)]
mod prompt_tests {
    use super::*;

    #[test]
    fn prompts_name_the_chosen_target_and_its_sentence_end() {
        let japanese = subtitle_prompt("ja");
        assert!(japanese.contains("natural Japanese subtitles") && japanese.contains("End each sentence with 。 or ？"));
        for prompt in [subtitle_prompt("th"), system_prompt("th", "ja", &[])] {
            assert!(prompt.contains("natural Thai subtitles") && prompt.contains("already Thai"), "{prompt}");
            assert!(prompt.contains("the way written Thai does") && !prompt.contains("Japanese") && !prompt.contains('。'), "{prompt}");
        }
    }

    #[test]
    fn every_target_code_is_one_whisper_reports() {
        for t in &TARGETS {
            assert!(whisper_rs::get_lang_id(t.code).is_some(), "{}", t.code);
        }
    }
}

#[cfg(test)]
mod reply_tests {
    use super::single_line;

    #[test]
    fn a_reply_with_one_sentence_per_line_becomes_one_line() {
        assert_eq!(single_line("気に入った？\nすごく気に入った。\n\n  どこに住んでるの？\n"), "気に入った？ すごく気に入った。 どこに住んでるの？");
        assert_eq!(single_line("  やあ。 元気？ "), "やあ。 元気？");
        assert_eq!(single_line(" \n "), "");
    }
}

#[cfg(test)]
mod unload_tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Arc;

    /// A fake Ollama: `/api/ps` lists `loaded`; `/api/generate` with keep_alive 0 removes the model
    /// (or answers 400 for a model named "stuck"). Every POST body is recorded.
    struct Fake {
        host: String,
        loaded: Arc<Mutex<Vec<String>>>,
        posts: Arc<Mutex<Vec<serde_json::Value>>>,
    }

    fn fake_ollama(initial: &[&str]) -> Fake {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let host = format!("http://{}", listener.local_addr().unwrap());
        let loaded = Arc::new(Mutex::new(initial.iter().map(|s| s.to_string()).collect::<Vec<_>>()));
        let posts = Arc::new(Mutex::new(Vec::new()));
        let (state, record) = (loaded.clone(), posts.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (state, record) = (state.clone(), record.clone());
                std::thread::spawn(move || serve(stream, &state, &record));
            }
        });
        Fake { host, loaded, posts }
    }

    fn serve(mut stream: std::net::TcpStream, loaded: &Mutex<Vec<String>>, posts: &Mutex<Vec<serde_json::Value>>) {
        let mut data = Vec::new();
        let mut buf = [0u8; 4096];
        let (head_end, length) = loop {
            let n = stream.read(&mut buf).unwrap_or(0);
            if n == 0 {
                return;
            }
            data.extend_from_slice(&buf[..n]);
            if let Some(pos) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&data[..pos]).to_lowercase();
                let length = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0)))
                    .unwrap_or(0);
                break (pos + 4, length);
            }
        };
        while data.len() < head_end + length {
            let n = stream.read(&mut buf).unwrap_or(0);
            if n == 0 {
                break;
            }
            data.extend_from_slice(&buf[..n]);
        }
        let request = String::from_utf8_lossy(&data[..head_end]).to_string();
        let (status, body) = if request.starts_with("GET /api/ps") {
            let models: Vec<_> = loaded.lock().unwrap().iter().map(|n| serde_json::json!({ "name": n })).collect();
            ("200 OK", serde_json::json!({ "models": models }))
        } else {
            let body: serde_json::Value = serde_json::from_slice(&data[head_end..]).unwrap_or_default();
            posts.lock().unwrap().push(body.clone());
            let name = body["model"].as_str().unwrap_or("").to_string();
            if name == "stuck" {
                ("400 Bad Request", serde_json::json!({ "error": "cannot unload" }))
            } else {
                loaded.lock().unwrap().retain(|n| *n != name);
                ("200 OK", serde_json::json!({ "done": true }))
            }
        };
        let body = body.to_string();
        let _ = write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
    }

    #[test]
    fn unloads_every_loaded_model_with_keep_alive_zero() {
        let fake = fake_ollama(&["big:55b", "small:7b"]);
        assert_eq!(unload_all_at(&fake.host), Ok(2));
        assert!(fake.loaded.lock().unwrap().is_empty());
        let posts = fake.posts.lock().unwrap();
        assert_eq!(posts.len(), 2);
        for (post, name) in posts.iter().zip(["big:55b", "small:7b"]) {
            assert_eq!(*post, serde_json::json!({ "model": name, "keep_alive": 0, "stream": false }));
        }
    }

    #[test]
    fn nothing_loaded_sends_no_unload_request() {
        let fake = fake_ollama(&[]);
        assert_eq!(unload_all_at(&fake.host), Ok(0));
        assert!(fake.posts.lock().unwrap().is_empty());
    }

    #[test]
    fn a_model_that_cannot_be_unloaded_is_named_in_the_error() {
        let fake = fake_ollama(&["ok:1b", "stuck"]);
        let error = unload_all_at(&fake.host).unwrap_err();
        assert!(error.contains("stuck") && error.contains("cannot unload"), "{error}");
    }

    #[test]
    fn a_server_that_is_not_running_holds_no_models() {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        assert_eq!(unload_all_at(&format!("http://127.0.0.1:{port}")), Ok(0));
    }
}

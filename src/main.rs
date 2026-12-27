#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod extra;

use std::{collections::hash_map::RandomState, fs, hash::{BuildHasher, Hasher}, path::PathBuf};
use tao::{
    dpi::{LogicalPosition, LogicalSize},
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy},
    window::{Window, WindowBuilder},
};
use wry::{PageLoadEvent, Rect, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows};

const BAR: f64 = 82.0;
const ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,Translate,OptimizationHints,MediaRouter,AutofillServerCommunication \
--disable-background-networking --disable-sync --disable-component-update --disable-breakpad \
--disable-domain-reliability --disable-client-side-phishing-detection --no-first-run --no-pings \
--renderer-process-limit=2 --disk-cache-size=52428800 \
--host-resolver-rules=\"MAP *.doubleclick.net ~NOTFOUND, MAP *.googlesyndication.com ~NOTFOUND, MAP *.googleadservices.com ~NOTFOUND, \
MAP *.google-analytics.com ~NOTFOUND, MAP *.adnxs.com ~NOTFOUND, MAP an.yandex.ru ~NOTFOUND, MAP mc.yandex.ru ~NOTFOUND, \
MAP *.taboola.com ~NOTFOUND, MAP *.outbrain.com ~NOTFOUND, MAP *.criteo.com ~NOTFOUND\"";

// Горячие клавиши на сайтах. Токен и postMessage спрятаны от скриптов страницы.
const KEYS: &str = r#"(()=>{const w=window.chrome.webview,post=w.postMessage.bind(w);
addEventListener('keydown',e=>{if(!e.isTrusted||!e.ctrlKey||e.altKey)return;
const k={KeyT:'t',KeyW:'w',KeyL:'l',KeyD:'d',Tab:'tab'}[e.code];
if(k){e.preventDefault();post('TOKEN '+k)}},true)})()"#;

enum Msg {
    Ui(String),
    Title(u32, String),
    Url(u32, String),
    Open(String),
    Key(String),
    Magnet(String),
    Download(u32, String, String),
    Done(String, bool),
    Note(String),
    Torrents(String),
}

struct Tab {
    id: u32,
    title: String,
    url: String, // пусто = домашняя страница
    view: Option<WebView>,
    used: u64,
    ws: String,
    busy: Vec<String>, // идущие загрузки
}

struct App {
    window: Window,
    ui: WebView,
    ctx: WebContext,
    proxy: EventLoopProxy<Msg>,
    tabs: Vec<Tab>,
    active: u32,
    next_id: u32,
    clock: u64,
    theme: String,
    theme_file: PathBuf,
    marks: Vec<(String, String)>, // (адрес, название)
    marks_file: PathBuf,
    token: String,
    cfg: serde_json::Value,
    data: PathBuf,
    args: String,
    settings: bool,
    downloads: Vec<(String, String, String)>, // адрес, файл, состояние
    note: String,
    torrent: Option<tokio::sync::mpsc::UnboundedSender<extra::Cmd>>,
}

fn colors(theme: &str) -> (&'static str, &'static str, &'static str) {
    match theme {
        "light" => ("#eef1f5", "#17202b", "#0b63ce"),
        "forest" => ("#12261f", "#e3f1e8", "#7fd1a0"),
        "droid" => ("#0d1117", "#e8fff1", "#3ddc84"),
        "neon" => ("#0a0014", "#f4eaff", "#ff2bd6"),
        "ocean" => ("#061a2b", "#e0f4ff", "#22d3ee"),
        "sakura" => ("#fff0f4", "#3d1f2b", "#d6336c"),
        "sunset" => ("#2b1836", "#ffe9df", "#ff9e64"),
        _ => ("#1b1f27", "#e6e9ef", "#6cb6ff"),
    }
}

const DIRECT: &str = r#"<script>document.querySelector('form').onsubmit=e=>{const v=e.target.q.value.trim();if(!v.includes(' ')&&v.includes('.')){e.preventDefault();location.href=v.includes('://')?v:'https://'+v}}</script>"#;

fn search_base(name: &str) -> &'static str {
    match name {
        "google" => "https://www.google.com/search",
        "bing" => "https://www.bing.com/search",
        _ => "https://duckduckgo.com/",
    }
}

fn home(theme: &str, search: &str, quick: &str) -> String {
    let (bg, fg, ac) = colors(theme);
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;");
    let tiles: String = quick.lines().filter_map(|l| l.trim().rsplit_once(' ')).map(|(n, u)| format!(
        r#"<a href="{}" style="color:{fg};border:1px solid {ac};border-radius:10px;padding:14px 20px;text-decoration:none">{}</a>"#,
        esc(&to_url(u, search)), esc(n))).collect();
    format!(
        r#"<!doctype html><meta charset="utf-8"><title>Новая вкладка</title>
<body style="margin:0;height:100vh;display:grid;place-content:center;gap:16px;background:{bg};color:{fg};font:16px 'Segoe UI',sans-serif">
<h1 style="margin:0;color:{ac}">Droid</h1>
<form action="{search}"><input name="q" autofocus placeholder="Поиск или адрес сайта"
style="width:min(520px,80vw);padding:12px;border-radius:8px;border:2px solid {ac};background:{bg};color:{fg}"></form>
<nav style="display:flex;flex-wrap:wrap;gap:10px;max-width:560px">{tiles}</nav>{DIRECT}"#
    )
}

fn to_url(input: &str, search: &str) -> String {
    let s = input.trim();
    if s.starts_with("http://") || s.starts_with("https://") {
        s.into()
    } else if !s.contains(' ') && (s.contains('.') || s.starts_with("localhost")) {
        format!("https://{s}")
    } else {
        let q: String = s.bytes().map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        }).collect();
        format!("{search}?q={q}")
    }
}

impl App {
    fn bounds(&self) -> Rect {
        let size: LogicalSize<f64> = self.window.inner_size().to_logical(self.window.scale_factor());
        Rect {
            position: LogicalPosition::new(0.0, BAR).into(),
            size: LogicalSize::new(size.width, (size.height - BAR).max(0.0)).into(),
        }
    }

    fn resize(&self) {
        let size: LogicalSize<f64> = self.window.inner_size().to_logical(self.window.scale_factor());
        let _ = self.ui.set_bounds(Rect {
            position: LogicalPosition::new(0.0, 0.0).into(),
            size: LogicalSize::new(size.width, BAR).into(),
        });
        if self.settings {
            let _ = self.ui.set_bounds(Rect {
                position: LogicalPosition::new(0.0, 0.0).into(),
                size: size.into(),
            });
        }
        for v in self.tabs.iter().filter_map(|t| t.view.as_ref()) {
            let _ = v.set_bounds(self.bounds());
        }
    }

    fn create_view(&mut self, id: u32, url: &str) -> Option<WebView> {
        let bounds = self.bounds();
        let (p1, p2, p3) = (self.proxy.clone(), self.proxy.clone(), self.proxy.clone());
        // Страницы сайтов не получают IPC: управлять браузером они не могут.
        let page = self.home_page();
        let (p4, token) = (self.proxy.clone(), self.token.clone());
        let (p5, p6, p7) = (self.proxy.clone(), self.proxy.clone(), self.proxy.clone());
        let folder = PathBuf::from(self.cfg["dir"].as_str().unwrap_or("."));
        let b = WebViewBuilder::with_web_context(&mut self.ctx)
            .with_additional_browser_args(&self.args)
            .with_browser_extensions_enabled(true)
            .with_extension_path(self.data.join("extensions"))
            .with_bounds(bounds)
            .with_navigation_handler(move |u| {
                if u.starts_with("magnet:") {
                    let _ = p5.send_event(Msg::Magnet(u));
                    return false;
                }
                true
            })
            .with_download_started_handler(move |url, path| {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
                let mut target = folder.join(&name);
                let mut n = 1;
                while target.exists() {
                    target = folder.join(format!("{n}-{name}"));
                    n += 1;
                }
                *path = target;
                let _ = p6.send_event(Msg::Download(id, url, name));
                true
            })
            .with_download_completed_handler(move |url, _, ok| {
                let _ = p7.send_event(Msg::Done(url, ok));
            })
            .with_initialization_script(&KEYS.replace("TOKEN", &self.token))
            .with_ipc_handler(move |req| {
                if let Some((t, key)) = req.body().split_once(' ') {
                    if t == token {
                        let _ = p4.send_event(Msg::Key(key.to_string()));
                    }
                }
            })
            .with_document_title_changed_handler(move |t| {
                let _ = p1.send_event(Msg::Title(id, t));
            })
            .with_on_page_load_handler(move |e, u| {
                if matches!(e, PageLoadEvent::Started) {
                    let _ = p2.send_event(Msg::Url(id, u));
                }
            })
            .with_new_window_req_handler(move |u| {
                let _ = p3.send_event(Msg::Open(u));
                false
            });
        let b = if url.is_empty() { b.with_html(page) } else { b.with_url(url) };
        b.build_as_child(&self.window).ok()
    }

    fn activate(&mut self, id: u32) {
        let Some(i) = self.tabs.iter().position(|t| t.id == id) else { return };
        self.active = id;
        self.settings = false;
        self.resize();
        self.clock += 1;
        self.tabs[i].used = self.clock;
        if self.tabs[i].view.is_none() {
            let url = self.tabs[i].url.clone();
            self.tabs[i].view = self.create_view(id, &url);
        }
        for t in &self.tabs {
            if let Some(v) = &t.view {
                let _ = v.set_visible(t.id == id);
                if t.id == id {
                    let _ = v.set_bounds(self.bounds());
                    let _ = v.zoom(self.cfg["zoom"].as_f64().unwrap_or(1.0));
                    let _ = v.focus();
                }
            }
        }
        // Усыпляем самые давние вкладки.
        let mut live: Vec<(u64, usize)> = self.tabs.iter().enumerate()
            .filter(|(_, t)| t.view.is_some() && t.busy.is_empty())
            .map(|(i, t)| (t.used, i))
            .collect();
        live.sort_unstable_by(|a, b| b.cmp(a));
        for &(_, i) in live.iter().skip(self.cfg["alive"].as_u64().unwrap_or(2).max(1) as usize) {
            self.tabs[i].view = None;
        }
    }

    fn space(&self) -> String {
        self.cfg["space"].as_str().unwrap_or("Дом").to_string()
    }

    fn switch_space(&mut self, name: &str) {
        self.cfg["space"] = name.into();
        let _ = fs::write(self.data.join("settings.json"), self.cfg.to_string());
        let last = self.tabs.iter().filter(|t| t.ws == name).max_by_key(|t| t.used).map(|t| t.id);
        match last {
            Some(id) => self.activate(id),
            None => self.open(String::new()),
        }
    }

    fn search(&self) -> &'static str {
        search_base(self.cfg["search"].as_str().unwrap_or("ddg"))
    }

    fn home_page(&self) -> String {
        home(&self.theme, self.search(), self.cfg["quick"].as_str().unwrap_or(""))
    }

    fn open(&mut self, url: String) {
        let home = self.cfg["homepage"].as_str().unwrap_or("").trim();
        let url = if url.is_empty() && !home.is_empty() { to_url(home, self.search()) } else { url };
        let id = self.next_id;
        self.next_id += 1;
        self.tabs.push(Tab { id, title: "Новая вкладка".into(), url, view: None, used: 0, busy: vec![], ws: self.space() });
        self.activate(id);
    }

    fn close(&mut self, id: u32) {
        let Some(i) = self.tabs.iter().position(|t| t.id == id) else { return };
        self.tabs.remove(i);
        if self.active == id {
            let space = self.space();
            self.switch_space(&space);
        }
    }

    fn key(&mut self, key: &str) {
        match key {
            "t" => {
                self.open(String::new());
                self.key("l");
                let _ = self.ui.evaluate_script("document.getElementById('url').value=''");
            }
            "w" => self.close(self.active),
            "d" => self.star(),
            "l" => {
                let _ = self.ui.focus();
                let _ = self.ui.evaluate_script("document.getElementById('url').focus()");
            }
            "tab" => {
                let space = self.space();
                let ids: Vec<u32> = self.tabs.iter().filter(|t| t.ws == space).map(|t| t.id).collect();
                if let Some(i) = ids.iter().position(|&x| x == self.active) {
                    let next = ids[(i + 1) % ids.len()];
                    self.activate(next);
                }
            }
            _ => {}
        }
    }

    fn star(&mut self) {
        let Some(t) = self.tabs.iter().find(|t| t.id == self.active) else { return };
        if t.url.is_empty() {
            return;
        }
        if let Some(i) = self.marks.iter().position(|m| m.0 == t.url) {
            self.marks.remove(i);
        } else {
            self.marks.push((t.url.clone(), t.title.replace(['\t', '\n', '\r'], " ")));
        }
        let text: String = self.marks.iter().map(|(u, n)| format!("{u}\t{n}\n")).collect();
        let _ = fs::write(&self.marks_file, text);
    }

    fn torrent(&mut self, cmd: extra::Cmd) {
        let dir = self.cfg["dir"].as_str().unwrap_or(".").to_string();
        let proxy = self.proxy.clone();
        let _ = self.torrent.get_or_insert_with(|| extra::torrents(dir, proxy)).send(cmd);
    }

    fn command(&mut self, msg: &str) {
        let (cmd, arg) = msg.split_once(' ').unwrap_or((msg, ""));
        let id = arg.parse().unwrap_or(0);
        let search = self.search();
        match cmd {
            "settings" => {
                if self.settings {
                    self.activate(self.active);
                } else {
                    self.settings = true;
                    for v in self.tabs.iter().filter_map(|t| t.view.as_ref()) {
                        let _ = v.set_visible(false);
                    }
                    self.resize();
                }
            }
            "set" => {
                if let Some((k, v)) = arg.split_once(' ') {
                    self.cfg[k] = serde_json::from_str(v).unwrap_or_else(|_| v.into());
                    let _ = fs::write(self.data.join("settings.json"), self.cfg.to_string());
                }
            }
            "magnet" => {
                let link = arg.trim();
                if link.starts_with("magnet:") || link.starts_with("http") {
                    let folder = self.cfg["dir"].as_str().unwrap_or(".").to_string();
                    self.torrent(extra::Cmd::Add(link.into(), folder));
                    self.note = "Торрент добавляется…".into();
                }
            }
            "pause" => self.torrent(extra::Cmd::Pause(id as usize)),
            "resume" => self.torrent(extra::Cmd::Resume(id as usize)),
            "install" => {
                let (input, root, proxy) = (arg.to_string(), self.data.join("extensions"), self.proxy.clone());
                self.note = "Устанавливаю…".into();
                std::thread::spawn(move || {
                    let text = extra::install(&input, &root).unwrap_or_else(|e| format!("Ошибка: {e}"));
                    let _ = proxy.send_event(Msg::Note(text));
                });
            }
            "remove" => {
                if let Some((folder, _)) = self.extensions().into_iter().find(|e| e.0 == arg) {
                    let _ = fs::remove_dir_all(self.data.join("extensions").join(folder));
                    self.note = "Удалено. Перезапустите браузер.".into();
                }
            }
            "wipe" => { let _ = self.ui.clear_all_browsing_data(); }
            "extdir" => { let _ = std::process::Command::new("explorer").arg(self.data.join("extensions")).spawn(); }
            "space" => self.switch_space(arg),
            "translate" => {
                let lang = self.cfg["lang"].as_str().unwrap_or("ru").to_string();
                if let Some(t) = self.tabs.iter_mut().find(|t| t.id == self.active) {
                    if let (true, Some(v)) = (t.url.starts_with("http"), &t.view) {
                        let q: String = t.url.bytes().map(|b| format!("%{b:02X}")).collect();
                        t.url = format!("https://translate.google.com/translate?sl=auto&tl={lang}&u={q}");
                        let _ = v.load_url(&t.url);
                    }
                }
            }
            "new" => self.open(String::new()),
            "key" => self.key(arg),
            "star" => self.star(),
            "tab" => self.activate(id),
            "close" => self.close(id),
            "theme" => {
                self.theme = arg.to_string();
                let _ = fs::write(&self.theme_file, arg);
                for t in &self.tabs {
                    if let (true, Some(v)) = (t.url.is_empty(), &t.view) {
                        let _ = v.load_html(&self.home_page());
                    }
                }
            }
            "go" | "back" | "forward" | "reload" => {
                let active = self.active;
                if let Some(t) = self.tabs.iter_mut().find(|t| t.id == active) {
                    let Some(v) = &t.view else { return };
                    match cmd {
                        "go" if !arg.trim().is_empty() => {
                            t.url = to_url(arg, search);
                            let _ = v.load_url(&t.url);
                        }
                        "back" => { let _ = v.evaluate_script("history.back()"); }
                        "forward" => { let _ = v.evaluate_script("history.forward()"); }
                        "reload" => { let _ = v.evaluate_script("location.reload()"); }
                        _ => {}
                    }
                }
            }
            _ => {} // "ready": только перерисовать
        }
    }

    /// (папка, название)
    fn extensions(&self) -> Vec<(String, String)> {
        fs::read_dir(self.data.join("extensions")).into_iter().flatten().flatten()
            .map(|e| {
                let folder = e.file_name().to_string_lossy().into_owned();
                let name = fs::read_to_string(e.path().join("manifest.json")).ok()
                    .and_then(|s| serde_json::from_str::<serde_json::Value>(s.trim_start_matches('\u{feff}')).ok())
                    .and_then(|v| v["name"].as_str().map(String::from))
                    .filter(|n| !n.starts_with("__MSG_"))
                    .unwrap_or_else(|| folder.clone());
                (folder, name)
            })
            .collect()
    }

    fn render(&self) {
        let tabs: Vec<_> = self.tabs.iter().map(|t| serde_json::json!({
            "id": t.id, "ws": t.ws, "title": t.title, "url": t.url, "sleep": t.view.is_none()
        })).collect();
        let state = serde_json::json!({ "tabs": tabs, "active": self.active, "theme": self.theme, "marks": self.marks,
            "cfg": self.cfg, "settings": self.settings, "ext": self.extensions(), "downloads": self.downloads, "note": self.note });
        let urls: Vec<(&str, &str)> = self.tabs.iter().map(|t| (t.url.as_str(), t.ws.as_str())).collect();
        let _ = fs::write(self.data.join("session.json"), serde_json::json!(urls).to_string());
        let _ = self.ui.evaluate_script(&format!("render({state})"));
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let event_loop = EventLoopBuilder::<Msg>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let window = WindowBuilder::new()
        .with_title("Droid Browser")
        .with_inner_size(LogicalSize::new(1200.0, 800.0))
        .build(&event_loop)?;

    let data = PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".into())).join("DroidBrowser");
    fs::create_dir_all(&data)?;
    fs::create_dir_all(data.join("extensions"))?;
    let mut cfg = serde_json::json!({"search":"ddg","restore":true,"adblock":true,"wipe":false,"alive":2,"space":"Дом","spaces":"Дом\nРабота\nУчёба\nИгры","lang":"ru","homepage":"","zoom":1,"quick":"YouTube youtube.com\nGoogle google.com\nGitHub github.com\nВикипедия ru.wikipedia.org"});
    cfg["dir"] = format!("{}\\Downloads", std::env::var("USERPROFILE").unwrap_or_default()).into();
    if let Some(saved) = fs::read_to_string(data.join("settings.json")).ok()
        .and_then(|s| serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&s).ok()) {
        for (k, v) in saved {
            cfg[k.as_str()] = v;
        }
    }
    let args = if cfg["adblock"] == false {
        ARGS.split(" --host-resolver-rules").next().unwrap_or(ARGS).to_string()
    } else {
        ARGS.to_string()
    };
    let session: Vec<(String, String)> = fs::read_to_string(data.join("session.json")).ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let theme_file = data.join("theme.txt");
    let theme = fs::read_to_string(&theme_file).unwrap_or_else(|_| "droid".into());
    let marks_file = data.join("bookmarks.txt");
    let marks = fs::read_to_string(&marks_file).unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(u, n)| (u.to_string(), n.to_string()))
        .collect();
    let token = format!("{:x}", RandomState::new().build_hasher().finish());
    let mut ctx = WebContext::new(Some(data.clone()));

    let ipc = proxy.clone();
    let ui = WebViewBuilder::with_web_context(&mut ctx)
        .with_additional_browser_args(&args)
        .with_browser_extensions_enabled(true)
        .with_html(include_str!("ui.html"))
        .with_ipc_handler(move |req| {
            let _ = ipc.send_event(Msg::Ui(req.body().clone()));
        })
        .build_as_child(&window)?;

    let mut app = App { window, ui, ctx, proxy, tabs: vec![], active: 0, next_id: 1, clock: 0, theme, theme_file, marks, marks_file, token, cfg, data, args, settings: false, downloads: vec![], note: String::new(), torrent: None };
    app.resize();
    if app.cfg["wipe"] == true {
        let _ = app.ui.clear_all_browsing_data();
    }
    if app.cfg["restore"] == true && !session.is_empty() {
        for (url, ws) in session {
            let id = app.next_id;
            app.next_id += 1;
            let title = if url.is_empty() { "Новая вкладка".into() } else { url.clone() };
            app.tabs.push(Tab { id, title, url, view: None, used: 0, busy: vec![], ws });
        }
        let space = app.space();
        app.switch_space(&space);
    } else {
        app.open(String::new());
    }

    event_loop.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => *flow = ControlFlow::Exit,
            Event::WindowEvent { event: WindowEvent::Resized(_), .. } => app.resize(),
            Event::UserEvent(msg) => {
                match msg {
                    Msg::Ui(s) => app.command(&s),
                    Msg::Key(k) => app.key(&k),
                    Msg::Magnet(link) => app.command(&format!("magnet {link}")),
                    Msg::Download(id, url, name) => {
                        if let Some(t) = app.tabs.iter_mut().find(|t| t.id == id) {
                            t.busy.push(url.clone());
                        }
                        app.downloads.push((url, name, "загружается".into()));
                    }
                    Msg::Done(url, ok) => {
                        for t in &mut app.tabs {
                            t.busy.retain(|u| *u != url);
                        }
                        if let Some(d) = app.downloads.iter_mut().rev().find(|d| d.0 == url) {
                            d.2 = if ok { "готово".into() } else { "ошибка".into() };
                        }
                    }
                    Msg::Note(text) => app.note = text,
                    Msg::Torrents(json) => {
                        let _ = app.ui.evaluate_script(&format!("torrents({json})"));
                        return;
                    }
                    Msg::Open(u) => {
                        if u.starts_with("http://") || u.starts_with("https://") {
                            app.open(u);
                        }
                    }
                    Msg::Title(id, title) => {
                        if let Some(t) = app.tabs.iter_mut().find(|t| t.id == id) {
                            t.title = title;
                        }
                    }
                    Msg::Url(id, url) => {
                        if let Some(t) = app.tabs.iter_mut().find(|t| t.id == id) {
                            t.url = if url.starts_with("http") { url } else { String::new() };
                        }
                    }
                }
                app.render();
            }
            _ => {}
        }
    })
}

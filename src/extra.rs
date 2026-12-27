use std::{fs, os::windows::process::CommandExt, path::Path, process::Command, sync::Arc, time::Duration};
use librqbit::{AddTorrent, AddTorrentOptions, Session, SessionOptions};
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};
use tao::event_loop::EventLoopProxy;
use crate::Msg;

/// Скачивает расширение из Chrome Web Store по ссылке или ID и распаковывает.
pub fn install(input: &str, root: &Path) -> Result<String, Box<dyn std::error::Error>> {
    let id = input.split(|c: char| !c.is_ascii_lowercase())
        .find(|s| s.len() == 32 && s.bytes().all(|b| b <= b'p'))
        .ok_or("не найден ID расширения")?;
    let tmp = std::env::temp_dir().join(format!("{id}.zip"));
    let url = format!("https://clients2.google.com/service/update2/crx?response=redirect&prodversion=140.0&acceptformat=crx3&x=id%3D{id}%26uc");
    let run = |c: &mut Command| c.creation_flags(0x08000000).status().map(|s| s.success());
    if !run(Command::new("curl.exe").args(["-fsSL", &url, "-o"]).arg(&tmp))? {
        return Err("не удалось скачать".into());
    }
    let crx = fs::read(&tmp)?;
    if crx.len() < 12 || &crx[..4] != b"Cr24" {
        return Err("магазин не вернул расширение".into());
    }
    let start = 12 + u32::from_le_bytes(crx[8..12].try_into()?) as usize;
    fs::write(&tmp, crx.get(start..).ok_or("файл повреждён")?)?;
    let dir = root.join(id);
    fs::create_dir_all(&dir)?;
    let ok = run(Command::new("tar.exe").arg("-xf").arg(&tmp).arg("-C").arg(&dir))?;
    let _ = fs::remove_file(&tmp);
    let _ = fs::remove_dir_all(dir.join("_metadata"));
    if !ok { return Err("не удалось распаковать".into()); }
    Ok("Расширение установлено. Перезапустите браузер.".into())
}

pub enum Cmd { Add(String, String), Pause(usize), Resume(usize) }

/// Торрент-клиент запускается только при первом использовании.
pub fn torrents(dir: String, proxy: EventLoopProxy<Msg>) -> UnboundedSender<Cmd> {
    let (tx, mut rx) = unbounded_channel();
    std::thread::spawn(move || {
        let Ok(rt) = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build() else { return };
        rt.block_on(async move {
            let session: Arc<Session> = match Session::new_with_opts(dir.into(), SessionOptions::default()).await {
                Ok(s) => s,
                Err(e) => { let _ = proxy.send_event(Msg::Note(format!("Торрент: {e}"))); return; }
            };
            let mut list: Vec<Arc<librqbit::ManagedTorrent>> = Vec::new();
            let (done_tx, mut done_rx) = unbounded_channel();
            let mut tick = tokio::time::interval(Duration::from_secs(1));
            loop {
                tokio::select! {
                    cmd = rx.recv() => match cmd {
                        Some(Cmd::Add(link, folder)) => {
                            let (s, done, p) = (session.clone(), done_tx.clone(), proxy.clone());
                            tokio::spawn(async move {
                                let opts = AddTorrentOptions { overwrite: true, output_folder: Some(folder), ..Default::default() };
                                match s.add_torrent(AddTorrent::from_url(link), Some(opts)).await {
                                    Ok(r) => if let Some(h) = r.into_handle() { let _ = done.send(h); },
                                    Err(e) => { let _ = p.send_event(Msg::Note(format!("Торрент: {e}"))); }
                                }
                            });
                        }
                        Some(Cmd::Pause(i)) => { if let Some(h) = list.get(i) { let _ = session.pause(h).await; } }
                        Some(Cmd::Resume(i)) => { if let Some(h) = list.get(i) { let _ = session.unpause(h).await; } }
                        None => break,
                    },
                    Some(h) = done_rx.recv() => list.push(h),
                    _ = tick.tick() => {
                        if list.is_empty() { continue; }
                        let rows: Vec<_> = list.iter().map(|h| {
                            let s = h.stats();
                            serde_json::json!({
                                "name": h.name().unwrap_or_else(|| "торрент".into()),
                                "pct": s.progress_bytes * 100 / s.total_bytes.max(1),
                                "speed": s.live.map(|l| l.download_speed.mbps).unwrap_or(0.0),
                            })
                        }).collect();
                        let _ = proxy.send_event(Msg::Torrents(serde_json::json!(rows).to_string()));
                    }
                }
            }
        });
    });
    tx
}

//! For games without a profile: a picture of the game's text box is read
//! locally with MeikiOCR by default (feeding the shared translation/TTS
//! pipeline), or sent to Gemini Vision when chosen as a fallback.

use std::collections::VecDeque;
use std::io::Write;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::screen::{self, Picture, Region, Screen, WindowId};
use crate::{die, engines, explain, meiki, translate, web, Opts, Pipeline};

/// Two pictures in a row that differ in less than this share of their
/// pixels are the same text box at rest; a blinking cursor stays below it.
const AT_REST: f64 = 0.005;
/// Pictures in a row at rest before one is read: text that appears letter
/// by letter is still coming.
const RESTS: u32 = 2;
/// A picture is new if it differs from each one already read in at least
/// this share of its pixels: about two characters in a text box.
const NEW: f64 = 0.001;
/// Pictures already read that are remembered, so that a text box that
/// cycles through a few looks is read once.
const REMEMBERED: usize = 8;
/// Text read before, sent along for Gemini's reference and duplicate checks.
const CONTEXT: usize = 6;
/// Minimum pause between Gemini Vision API calls.
const GEMINI_INTERVAL: Duration = Duration::from_secs(1);
/// Minimum pause between local MeikiOCR reads.
const MEIKI_INTERVAL: Duration = Duration::from_millis(80);
const RETRY_AFTER: Duration = Duration::from_secs(5);
/// How long a game is given to open its window.
const WINDOW_WITHIN: Duration = Duration::from_secs(20);

/// Which OCR engine reads pictures of the game's text box.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Backend {
    /// Local ONNX models (MeikiOCR): fast, offline, works with any translator.
    #[default]
    Meiki,
    /// Gemini Vision API: reads and translates the picture in one request.
    Gemini,
}

impl Backend {
    pub const ALL: [(Backend, &'static str, &'static str); 2] = [
        (Backend::Meiki, "meiki", "MeikiOCR (offline)"),
        (Backend::Gemini, "gemini", "Gemini Vision"),
    ];

    pub fn id(self) -> &'static str {
        Backend::ALL.iter().find(|b| b.0 == self).unwrap().1
    }

    pub fn named(id: &str) -> Option<Backend> {
        Backend::ALL.iter().find(|b| b.1 == id).map(|b| b.0)
    }

    pub fn label(self) -> &'static str {
        Backend::ALL.iter().find(|b| b.0 == self).unwrap().2
    }
}

fn backend_file() -> PathBuf {
    config_dir("XDG_CONFIG_HOME", ".config").join("ocr.json")
}

/// The OCR backend saved in `ocr.json`, defaulting to offline `Meiki`.
pub fn chosen() -> Backend {
    let text = std::fs::read_to_string(backend_file()).unwrap_or_default();
    serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| v["engine"].as_str().and_then(Backend::named))
        .unwrap_or_default()
}

pub fn save_chosen(backend: Backend) -> Result<(), String> {
    let body = format!("{:#}\n", json!({"engine": backend.id()}));
    write_atomic(&backend_file(), body.as_bytes(), false).map_err(|e| format!("Không lưu được thiết lập OCR: {e}"))
}

/// What a reader needs of the command line and shared output pipeline.
#[derive(Clone)]
pub struct Settings {
    translate: bool,
    to: String,
    model: Option<String>,
    clip: bool,
    debug: bool,
    pick: bool,
    backend: Option<Backend>,
    pipe: Option<Arc<Pipeline>>,
}

impl Settings {
    pub(crate) fn of(o: &Opts, pipe: Option<Arc<Pipeline>>) -> Settings {
        Settings {
            translate: o.translate,
            to: o.to.clone(),
            model: o.model.clone(),
            clip: o.clip,
            debug: o.debug,
            pick: o.pick,
            backend: o.ocr,
            pipe,
        }
    }

    /// Command-line `--ocr` if given, else the backend saved on the overlay.
    pub fn effective_backend(&self) -> Backend {
        self.backend.unwrap_or_else(chosen)
    }

    /// Clears a CLI `--ocr` override once the user explicitly picks on the UI.
    pub fn clear_override(&mut self) {
        self.backend = None;
    }

    /// Consumes a one-time `--pick` request when starting on the overlay.
    pub fn take_pick(&mut self) -> bool {
        std::mem::replace(&mut self.pick, false)
    }
}

/// Whether the text comes from pictures, and from which reader: starting a
/// new one retires the one before.
#[derive(Default)]
pub struct Control {
    on: AtomicBool,
    reader: AtomicU64,
}

impl Control {
    pub fn on(&self) -> bool {
        self.on.load(Ordering::Relaxed)
    }

    pub fn stop(&self) {
        self.on.store(false, Ordering::Relaxed);
    }

    fn begin(&self) -> u64 {
        self.on.store(true, Ordering::Relaxed);
        self.reader.fetch_add(1, Ordering::Relaxed) + 1
    }

    fn wants(&self, reader: u64) -> bool {
        self.on() && self.reader.load(Ordering::Relaxed) == reader
    }
}

pub fn config_dir(variable: &str, under_home: &str) -> PathBuf {
    let dir = std::env::var_os(variable).map(PathBuf::from);
    dir.or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(under_home))).unwrap_or_else(|| PathBuf::from(".")).join("vntext")
}

/// Writes `bytes` to a sibling file and renames it into place, so an interrupted
/// write or a full disk never leaves half a file or deletes what was there.
/// With `secret`, only its owner can read the file from the moment it is made.
pub fn write_atomic(path: &std::path::Path, bytes: &[u8], secret: bool) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = path.parent().ok_or_else(|| std::io::Error::other("no parent directory"))?;
    std::fs::create_dir_all(parent)?;
    let name = path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
    let temp = parent.join(format!(".{name}.{}.{}.tmp", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    if secret {
        opts.mode(0o600);
    }
    let wrote = opts.open(&temp).and_then(|mut file| {
        file.write_all(bytes)?;
        file.sync_all()
    });
    if let Err(e) = wrote.and_then(|_| std::fs::rename(&temp, path)) {
        let _ = std::fs::remove_file(&temp);
        return Err(e);
    }
    Ok(())
}

/// The file of text boxes: `game, left, top, right, bottom` on each line,
/// the numbers in fractions of the window.
fn regions_file() -> PathBuf {
    config_dir("XDG_CONFIG_HOME", ".config").join("regions.tsv")
}

fn parse_region(line: &str, game: &str) -> Option<Region> {
    let mut columns = line.split('\t');
    if columns.next()? != game {
        return None;
    }
    let mut number = || columns.next()?.parse::<f64>().ok();
    Some(Region { left: number()?, top: number()?, right: number()?, bottom: number()? })
}

pub fn saved_region_in(text: &str, game: &str) -> Option<Region> {
    text.lines()
        .rev()
        .find_map(|line| parse_region(line, game))
        .or_else(|| {
            let (base, _) = game.split_once('/')?;
            text.lines().rev().find_map(|line| parse_region(line, base))
        })
}

pub fn saved_region(game: &str) -> Option<Region> {
    let file = std::fs::read_to_string(regions_file()).ok()?;
    saved_region_in(&file, game)
}

pub fn save_region(game: &str, region: Region) {
    let file = regions_file();
    let mut lines: Vec<String> = std::fs::read_to_string(&file).unwrap_or_default().lines().map(str::to_string).collect();
    lines.retain(|line| parse_region(line, game).is_none());
    lines.push(format!("{game}\t{:.4}\t{:.4}\t{:.4}\t{:.4}", region.left, region.top, region.right, region.bottom));
    if let Err(e) = write_atomic(&file, (lines.join("\n") + "\n").as_bytes(), false) {
        eprintln!("cannot save the text box to {}: {e}", file.display());
    }
}

/// Asks in the terminal where the text box is: the pointer is put on two of
/// its corners.
fn pick(screen: &dyn Screen, window: &WindowId) -> Region {
    let corner = |which: &str| loop {
        eprintln!("put the pointer on the {which} corner of the game's text box, then press Enter here");
        let mut line = String::new();
        if std::io::stdin().read_line(&mut line).unwrap_or(0) == 0 {
            die("no text box picked");
        }
        match screen.pointer(window) {
            Some(at) => break at,
            None => eprintln!("the pointer is not on the game's window"),
        }
    };
    let (a, b) = (corner("top left"), corner("bottom right"));
    let region = Region { left: a.0.min(b.0), top: a.1.min(b.1), right: a.0.max(b.0), bottom: a.1.max(b.1) };
    if region.right - region.left < 0.02 || region.bottom - region.top < 0.02 {
        die("the two corners are too close together");
    }
    region
}

/// The window of the game, given `WINDOW_WITHIN` to appear.
fn wait_for_window(screen: &dyn Screen, pid: u32) -> Option<WindowId> {
    let started = Instant::now();
    loop {
        if let Some(window) = screen.window_of(pid) {
            return Some(window);
        }
        if started.elapsed() >= WINDOW_WITHIN {
            return None;
        }
        thread::sleep(Duration::from_millis(500));
    }
}

/// Tells the reader something went wrong, in the terminal and on the strip.
fn notice(hub: &web::Hub, text: &str) {
    eprintln!("\x1b[33m{text}\x1b[0m");
    hub.publish(json!({"type": "notice", "text": text}).to_string());
}

/// Tells the reader what went wrong in plain words on the strip; the raw
/// error is in the terminal.
fn trouble(hub: &web::Hub, raw: &str) {
    eprintln!("\x1b[33m{raw}\x1b[0m");
    hub.publish(explain::event("notice", raw));
}

/// Starts reading the game's text box from pictures, in place of whoever
/// read it before. It goes on until `control` is stopped or given to another.
pub fn spawn(pid: u32, settings: Settings, hub: web::Hub, control: Arc<Control>) {
    let reader = control.begin();
    thread::spawn(move || {
        if let Err(e) = read(pid, &settings, &hub, &control, reader) {
            trouble(&hub, &format!("OCR: {e}"));
            if control.wants(reader) {
                control.stop();
            }
        }
    });
}

fn read(pid: u32, o: &Settings, hub: &web::Hub, control: &Control, reader: u64) -> Result<(), String> {
    let screen = screen::open()?;
    let window = wait_for_window(&*screen, pid).ok_or("the game has no window that can be pictured")?;
    let game = screen::game_id(pid);
    let region = saved_region(&game).ok_or("no text box picked yet")?;
    let backend = o.effective_backend();

    let mut gemini = match backend {
        Backend::Meiki => {
            eprintln!("reading the text box of {game} with MeikiOCR (offline)");
            if let Some(pipe) = &o.pipe {
                pipe.restore_service();
            }
            None
        }
        Backend::Gemini => {
            let model = o.model.clone().filter(|_| translate::chosen() == translate::Service::Gemini);
            let translator = translate::Translator::new(&o.to, model, Some(translate::Service::Gemini))?;
            eprintln!("reading the text box of {game} with {}", translator.client.model);
            if o.translate {
                translate::set_at_work(translator.client.service);
            }
            Some(translator)
        }
    };

    let cooldown = match backend {
        Backend::Meiki => MEIKI_INTERVAL,
        Backend::Gemini => GEMINI_INTERVAL,
    };
    let mut before: Option<Picture> = None;
    let mut rests = 0u32;
    let mut read: VecDeque<Picture> = VecDeque::new();
    let mut context: VecDeque<String> = VecDeque::new();
    let mut asked = Instant::now() - cooldown;
    let mut refused: Option<String> = None;
    let mut renewed = false;
    loop {
        thread::sleep(screen.interval(&window));
        if !control.wants(reader) {
            return Ok(());
        }
        let Some(now) = screen.grab(&window, region) else {
            let why = screen.refused(&window);
            if why.is_some() && why != refused {
                let why = why.as_deref().unwrap_or_default();
                if explain::not_authorized(why) {
                    trouble(hub, &format!("screenshot: {why}"));
                } else {
                    eprintln!("\x1b[33mno picture of the window: {why}\x1b[0m");
                }
            }
            refused = why;
            continue;
        };
        refused = None;
        rests = if before.as_ref().is_some_and(|b| b.difference(&now) < AT_REST) { rests + 1 } else { 0 };
        before = Some(now.light());
        if rests < RESTS || asked.elapsed() < cooldown || read.iter().any(|p| p.difference(&now) < NEW) {
            continue;
        }

        asked = Instant::now();
        match backend {
            Backend::Meiki => {
                if o.debug {
                    let png = now.color_png();
                    let file = config_dir("XDG_CACHE_HOME", ".cache").join("ocr.png");
                    let _ = std::fs::write(&file, &png);
                    eprintln!("\x1b[2m  meikiocr {}x{}, {} bytes ({})\x1b[0m", now.raw_width, now.raw_height, png.len(), file.display());
                }
                let mut loading = false;
                let out = match meiki::read_bgr(&now.bgr, now.raw_width, now.raw_height, |msg| {
                    loading = true;
                    notice(hub, msg);
                }) {
                    Ok(out) => out,
                    Err(e) => {
                        trouble(hub, &format!("OCR: {e}"));
                        thread::sleep(RETRY_AFTER);
                        continue;
                    }
                };
                if o.debug {
                    eprintln!("\x1b[2m  read in {} ms\x1b[0m", asked.elapsed().as_millis());
                }
                read.push_back(now.light());
                if read.len() > REMEMBERED {
                    read.pop_front();
                }
                let text = out.text();
                if text.is_empty() {
                    eprintln!("\x1b[2m  meikiocr found no Japanese text in the picture ({} ms)\x1b[0m", asked.elapsed().as_millis());
                    if loading {
                        hub.publish(json!({"type": "toast", "text": "OCR offline đã sẵn sàng. Đang chờ câu thoại…"}).to_string());
                    }
                    continue;
                }
                if context.back() == Some(&text) || !control.wants(reader) {
                    if loading {
                        hub.publish(json!({"type": "toast", "text": "OCR offline đã sẵn sàng."}).to_string());
                    }
                    continue;
                }
                if let Some(pipe) = &o.pipe {
                    let raw = match &out.speaker {
                        Some(s) => format!("{s}\n{text}"),
                        None => text.clone(),
                    };
                    let passage = engines::Passage { speaker: out.speaker, lines: out.lines, raw };
                    pipe.emit("ocr", None, passage, Vec::new(), Vec::new(), None);
                } else {
                    emit_plain(hub, o.clip, out.speaker, &out.lines, None, false);
                }
                context.push_back(text);
                if context.len() > CONTEXT {
                    context.pop_front();
                }
            }
            Backend::Gemini => {
                let translator = gemini.as_mut().unwrap();
                let png = now.png();
                if o.debug {
                    let file = config_dir("XDG_CACHE_HOME", ".cache").join("ocr.png");
                    let _ = std::fs::write(&file, &png);
                    eprintln!("\x1b[2m  sending {}x{}, {} bytes ({})\x1b[0m", now.width, now.height, png.len(), file.display());
                }
                let earlier: Vec<String> = context.iter().cloned().collect();
                let shown = match translator.client.read(&png, &earlier, o.translate) {
                    Ok(shown) => shown,
                    Err(e) if e.contains("404") && !renewed => {
                        renewed = true;
                        match translator.client.renew() {
                            Ok(model) => eprintln!("\x1b[33mOCR: {e}; the model set up is not there, reading with {model} instead\x1b[0m"),
                            Err(why) => trouble(hub, &format!("OCR: {e} ({why})")),
                        }
                        continue;
                    }
                    Err(e) => {
                        trouble(hub, &format!("OCR: {e}"));
                        thread::sleep(RETRY_AFTER);
                        continue;
                    }
                };
                if o.debug {
                    eprintln!("\x1b[2m  answered in {} ms\x1b[0m", asked.elapsed().as_millis());
                }
                read.push_back(now.light());
                if read.len() > REMEMBERED {
                    read.pop_front();
                }
                if shown.text.is_empty() {
                    eprintln!("\x1b[2m  the model found no Japanese text in the picture ({} ms)\x1b[0m", asked.elapsed().as_millis());
                }
                if shown.text.is_empty() || context.back() == Some(&shown.text) || !control.wants(reader) {
                    continue;
                }
                let lines: Vec<String> = shown.text.lines().map(str::to_string).collect();
                let retranslatable = o.pipe.as_ref().is_some_and(|p| p.has_translator());
                let seq = emit_plain(hub, o.clip, shown.speaker.clone(), &lines, shown.translation.as_deref(), retranslatable);
                if let Some(translation) = shown.translation {
                    hub.publish(json!({"type": "translation", "seq": seq, "tr": translation}).to_string());
                    translator.store(&[translate::Line { speaker: shown.speaker, text: shown.text.clone() }], vec![translation], translate::Via::Model);
                }
                context.push_back(shown.text);
                if context.len() > CONTEXT {
                    context.pop_front();
                }
            }
        }
    }
}

fn emit_plain(
    hub: &web::Hub,
    clip: bool,
    speaker: Option<String>,
    lines: &[String],
    translation: Option<&str>,
    retranslatable: bool,
) -> u64 {
    let seq = hub.next_seq();
    speaker.iter().for_each(|name| println!("\x1b[1;33m{name}\x1b[0m"));
    lines.iter().for_each(|l| println!("{l}"));
    if let Some(tr) = translation {
        println!("\x1b[36m{tr}\x1b[0m");
    }
    let _ = std::io::stdout().flush();
    let joined = lines.join("\n");
    if clip {
        let _ = Command::new("wl-copy").arg("--").arg(&joined).status();
    }
    hub.publish(
        json!({
            "type": "message",
            "seq": seq,
            "source": "ocr",
            "retranslatable": retranslatable,
            "name": speaker,
            "lines": lines,
            "translating": translation.is_some(),
        })
        .to_string(),
    );
    seq
}

/// Writes the text box of the game as the active OCR backend sees it.
pub fn shot(pid: u32, file: &str, backend: Option<Backend>) {
    let screen = screen::open().unwrap_or_else(|e| die(&e));
    let window = wait_for_window(&*screen, pid).unwrap_or_else(|| die("the process has no window that can be pictured"));
    let region = saved_region(&screen::game_id(pid)).unwrap_or_else(|| die("no text box picked yet: run `vntext ocr` first"));
    let Some(picture) = screen.grab(&window, region) else {
        die(&format!("no picture of the window: {}", screen.refused(&window).unwrap_or_else(|| "it is not shown".to_string())));
    };
    let mode = backend.unwrap_or_else(chosen);
    let (bytes, w, h) = match mode {
        Backend::Meiki if !picture.bgr.is_empty() => (picture.color_png(), picture.raw_width, picture.raw_height),
        _ => (picture.png(), picture.width, picture.height),
    };
    std::fs::write(file, bytes).unwrap_or_else(|e| die(&format!("cannot write {file}: {e}")));
    eprintln!("{:?}: {}x{} ({}) written to {file}", window, w, h, mode.id());
    crate::leave(0);
}

/// The game is read from pictures alone. With `reading` it starts at once;
/// without, it waits for the reader to ask for it on the overlay.
pub fn run(pid: u32, o: &Opts, reading: bool) {
    let pipe = Pipeline::start_with(pid, o, reading);
    if o.overlay {
        if !reading {
            notice(&pipe.hub, "Chưa nhận ra engine của game này. Mở bánh răng → tab OCR để đọc khung thoại bằng ảnh.");
        }
    } else {
        let screen = screen::open().unwrap_or_else(|e| die(&e));
        let window = wait_for_window(&*screen, pid).unwrap_or_else(|| die("the process has no window that can be pictured"));
        let game = screen::game_id(pid);
        if o.pick || saved_region(&game).is_none() {
            if matches!(window, WindowId::Kwin(_)) {
                die("the text box of a Wayland window cannot be picked in the terminal: run with --overlay and pick it on the strip");
            }
            save_region(&game, pick(&*screen, &window));
        }
        spawn(pid, Settings::of(o, Some(pipe.clone())), pipe.hub.clone(), pipe.pictures.clone());
    }
    while std::path::Path::new(&format!("/proc/{pid}")).exists() {
        thread::sleep(Duration::from_millis(500));
        if !o.overlay && !pipe.pictures.on() {
            // without an overlay nothing can start the reader again
            crate::leave(1);
        }
    }
    die("target process is gone");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn region_lines() {
        let region = Region { left: 0.1, top: 0.7, right: 0.9, bottom: 0.95 };
        assert_eq!(parse_region("game.exe\t0.1000\t0.7000\t0.9000\t0.9500", "game.exe"), Some(region));
        assert_eq!(parse_region("other.exe\t0.1\t0.7\t0.9\t0.95", "game.exe"), None);
        assert_eq!(parse_region("game.exe\t0.1\t0.7", "game.exe"), None);
        let legacy = "Ryujinx\t0.1000\t0.7000\t0.9000\t0.9500\n";
        assert_eq!(saved_region_in(legacy, "Ryujinx/0100F6A00A684000"), Some(region));
        let specific = format!("{legacy}Ryujinx/0100F6A00A684000\t0.2000\t0.6000\t0.8000\t0.9000\n");
        assert_eq!(saved_region_in(&specific, "Ryujinx/0100F6A00A684000"), Some(Region { left: 0.2, top: 0.6, right: 0.8, bottom: 0.9 }));
    }

    #[test]
    fn backend_names_round_trip() {
        assert_eq!(Backend::default(), Backend::Meiki);
        for (backend, id, _) in Backend::ALL {
            assert_eq!(Backend::named(id), Some(backend));
            assert_eq!(backend.id(), id);
        }
        assert_eq!(Backend::named("unknown"), None);
    }

    #[test]
    fn atomic_writes_preserve_modes_and_clean_temporaries() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("vntext-atomic-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let secret = dir.join("translate.json");
        write_atomic(&secret, b"first", true).unwrap();
        assert_eq!(std::fs::read(&secret).unwrap(), b"first");
        assert_eq!(std::fs::metadata(&secret).unwrap().permissions().mode() & 0o777, 0o600);
        write_atomic(&secret, b"second", true).unwrap();
        assert_eq!(std::fs::read(&secret).unwrap(), b"second");
        assert_eq!(std::fs::metadata(&secret).unwrap().permissions().mode() & 0o777, 0o600);
        let entries: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().collect();
        assert_eq!(entries.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_reader_retires_the_old() {
        let control = Control::default();
        let first = control.begin();
        assert!(control.wants(first));
        let second = control.begin();
        assert!(!control.wants(first) && control.wants(second));
        control.stop();
        assert!(!control.wants(second));
    }
}

// Bytes are taken a few at a time with `chunks_exact` throughout, which
// reads as plainly as `as_chunks`; tuples of channels are kept unnamed.
#![allow(clippy::chunks_exact_to_as_chunks, clippy::type_complexity)]

mod dict;
mod doctor;
mod engines;
mod explain;
mod install;
mod kwin;
mod launcher;
mod meiki;
mod mem;
mod ocr;
mod overlay;
mod screen;
mod text;
mod tray;
mod translate;
mod web;
mod tts;
mod yomitan;

use std::collections::{HashSet, VecDeque};
use std::io::Write;
use std::process::{exit, Command};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use engines::Engine;
use mem::Proc;
use text::{Cfg, Enc, Hit};

const USAGE: &str = "\
vntext - read Japanese text out of a running game or emulator

usage:
  vntext                                                 open the window that lists running games
  vntext install                                         put vntext in the application menu
  vntext doctor                                          check what vntext needs on this machine
  vntext auto    <pid|name> [--clip]                     follow a game whose engine has a profile
  vntext ocr     <pid|name> [--ocr meiki|gemini] [--pick] [--clip]
                                                         read the text box of any game from pictures of it
                                                         (offline MeikiOCR by default, or Gemini Vision)

for looking into a game that has no profile yet:
  vntext strings <pid|name> [--min N] [--all]            dump every Japanese string in memory
  vntext find    <pid|name> <text> [--all]               locate a known string
  vntext watch   <pid|name> <hex addr> <utf8|utf16|sjis> [--clip]
  vntext shot    <pid|name> <file.png>                   write the text box as ocr would send it

  --min N   minimum characters per string (default 4)
  --all     also scan read-only memory
  --clip    copy each line to the clipboard (wl-copy)
  --ocr     ocr backend: meiki (offline ONNX, default) or gemini (Gemini Vision)
  --pick    ocr: point out the text box again (asked the first time a game is read)

auto, ocr and watch also take:
  --raw          print text as the engine stores it, control codes included
  --debug        log every change of the cells that hold a reading position
  --web          serve a live page for reading with Yomitan (http://127.0.0.1:8777)
  --open         with --web: open the page in the browser
  --port N       port for --web
  --overlay      show each message, translated if --translate is given, in a strip by the game's window
  --translate    translate each message, with the service named by --via (Google Translate when
                 that service has no key)
  --to LANG      target language (default vi)
  --via NAME     who translates: gemini, openai, deepseek, claude, local (a server that speaks like
                 OpenAI's) or google; default: the one chosen on the overlay, or gemini. Keys come from
                 the overlay's settings or from GEMINI_API_KEY, OPENAI_API_KEY, DEEPSEEK_API_KEY,
                 ANTHROPIC_API_KEY
  --model ID     model to translate with (default: the one set up; for gemini the newest Flash-Lite)
  --google       the same as --via google: Google Translate, which needs no key. It also steps in
                 when a key is missing and for a passage the chosen service fails on";

/// A string must stay unchanged this long before it is printed (typewriter effects).
const STABLE: Duration = Duration::from_millis(250);
const TICK: Duration = Duration::from_millis(50);
const READ_LEN: usize = 4096;
/// Printed lines remembered for duplicate / fragment suppression.
const HISTORY: usize = 30;

pub(crate) struct Opts {
    args: Vec<String>,
    min: usize,
    all: bool,
    clip: bool,
    raw: bool,
    translate: bool,
    to: String,
    model: Option<String>,
    web: bool,
    open: bool,
    port: u16,
    debug: bool,
    pick: bool,
    overlay: bool,
    via: Option<translate::Service>,
    ocr: Option<ocr::Backend>,
}

fn parse_args() -> Opts {
    let mut o = Opts {
        args: Vec::new(),
        min: 4,
        all: false,
        clip: false,
        raw: false,
        translate: false,
        to: "vi".to_string(),
        model: None,
        web: false,
        open: false,
        port: 8777,
        debug: false,
        pick: false,
        overlay: false,
        via: None,
        ocr: None,
    };
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--all" => o.all = true,
            "--clip" => o.clip = true,
            "--raw" => o.raw = true,
            "--translate" => o.translate = true,
            "--web" => o.web = true,
            "--open" => o.open = true,
            "--debug" => o.debug = true,
            "--pick" => o.pick = true,
            "--overlay" => o.overlay = true,
            "--google" => o.via = Some(translate::Service::Google),
            "--via" => {
                let named = it.next().and_then(|v| translate::Service::named(&v));
                o.via = Some(named.unwrap_or_else(|| die("--via needs one of: gemini, openai, deepseek, claude, local, google")));
            }
            "--ocr" => {
                let named = it.next().and_then(|v| ocr::Backend::named(&v));
                o.ocr = Some(named.unwrap_or_else(|| die("--ocr needs one of: meiki, gemini")));
            }
            "--to" => o.to = it.next().unwrap_or_else(|| die("--to needs a language")),
            "--model" => o.model = Some(it.next().unwrap_or_else(|| die("--model needs a model id"))),
            "--port" => o.port = it.next().and_then(|v| v.parse().ok()).unwrap_or_else(|| die("--port needs a number")),
            "--min" => o.min = it.next().and_then(|v| v.parse().ok()).unwrap_or_else(|| die("--min needs a number")),
            _ => o.args.push(a),
        }
    }
    o
}

fn die(msg: &str) -> ! {
    eprintln!("{msg}");
    leave(1)
}

/// Serves the page for reading in a browser, and opens it there if asked.
fn serve(hub: &web::Hub, o: &Opts) {
    let port = match hub.serve(o.port) {
        Ok(port) => port,
        Err(e) => die(&format!("cannot serve on port {}: {e}", o.port)),
    };
    let page = format!("http://127.0.0.1:{port}");
    if port != o.port {
        eprintln!("port {} is busy; using {port}", o.port);
    }
    eprintln!("page for Yomitan: {page}");
    if o.open {
        if let Err(e) = Command::new("xdg-open").arg(&page).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn() {
            eprintln!("\x1b[33mcannot open {page} in a browser: {e}\x1b[0m");
        }
    }
}

/// Set once the program has begun to end.
static LEAVING: AtomicBool = AtomicBool::new(false);

/// Ends the program, taking out of KWin what was put there while that can
/// still be done.
fn leave(code: i32) -> ! {
    LEAVING.store(true, Ordering::SeqCst);
    tts::cleanup();
    kwin::cleanup();
    exit(code)
}

thread_local! {
    /// This thread is in `guarded`, which takes care of a panic itself.
    static GUARDED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `f`, which is allowed to fail by panicking: its panic is told and
/// gives `None`, and does not end the program.
fn guarded<T>(f: impl FnOnce() -> T) -> Option<T> {
    let before = GUARDED.replace(true);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).ok();
    GUARDED.set(before);
    result
}

/// Has a panic on any thread end the program. Else the rest would go on
/// without that thread: a reading with no strip on screen, translations
/// that never come. Started from the launcher, the end and its last words
/// are shown there.
fn end_on_panic() {
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        report(info);
        // a panic while the program ends already is left to unwind
        if !LEAVING.load(Ordering::SeqCst) && !GUARDED.get() {
            leave(101);
        }
    }));
}

fn open(target: &str) -> Proc {
    let pid = mem::resolve(target).unwrap_or_else(|e| die(&e));
    Proc::open(pid).unwrap_or_else(|e| {
        let hint = if e.kind() == std::io::ErrorKind::PermissionDenied {
            mem::denied_cli_hint(pid, &mem::diagnose_denied(pid))
        } else {
            String::new()
        };
        die(&format!("cannot open pid {pid}: {e}{hint}"))
    })
}

fn main() {
    end_on_panic();
    let o = parse_args();
    let cfg = Cfg { min_chars: o.min, min_kana: 2 };
    let a: Vec<&str> = o.args.iter().map(String::as_str).collect();
    match a.as_slice() {
        [] => launcher::run(),
        ["--help"] | ["-h"] => println!("{USAGE}"),
        ["install"] => match install::all() {
            Ok(done) => println!("{done}"),
            Err(e) => die(&e),
        },
        ["doctor"] => doctor::run(),
        ["auto", target] => {
            let p = open(target);
            eprintln!("scanning...");
            match engines::detect(&p) {
                Some(engine) => follow(p, engine.into(), &o),
                // without a profile the overlay offers to read pictures of the text box
                None if o.overlay => ocr::run(p.pid, &o, false),
                None => die(&format!("no profile knows this game's engine. Its text box can be read from pictures instead:\n  vntext ocr {target} --translate --overlay")),
            }
        }
        ["ocr", target] => ocr::run(mem::resolve(target).unwrap_or_else(|e| die(&e)), &o, true),
        ["shot", target, file] => ocr::shot(mem::resolve(target).unwrap_or_else(|e| die(&e)), file, o.ocr),
        ["strings", target] => strings(open(target), cfg, &o),
        ["find", target, needle] => find(open(target), needle, &o),
        ["watch", target, addr, enc] => {
            let addr = u64::from_str_radix(addr.trim_start_matches("0x"), 16).unwrap_or_else(|_| die("bad address"));
            let enc = Enc::parse(enc).unwrap_or_else(|| die("encoding must be utf8, utf16 or sjis"));
            watch(open(target), addr, enc, &o)
        }
        _ => die(USAGE),
    }
}

fn full_scan(p: &Proc, cfg: &Cfg, all: bool) -> std::io::Result<(Vec<Hit>, mem::Stats)> {
    let mut hits = Vec::new();
    let stats = p.scan(all, |base, data, limit, _| text::scan(data, base, limit, cfg, &mut hits))?;
    Ok((hits, stats))
}

fn strings(p: Proc, cfg: Cfg, o: &Opts) {
    let t = Instant::now();
    let (hits, stats) = full_scan(&p, &cfg, o.all).unwrap_or_else(|e| die(&format!("scan failed: {e}")));
    let mut seen = HashSet::new();
    let mut out = std::io::stdout().lock();
    for h in &hits {
        if seen.insert(h.text.as_str()) {
            let _ = writeln!(out, "{:012x} {:5} {}", h.addr, h.enc.name(), h.text.replace('\n', "\\n"));
        }
    }
    eprintln!(
        "{} strings ({} unique) in {} MB, {} mappings, {:.2}s",
        hits.len(),
        seen.len(),
        stats.bytes >> 20,
        stats.maps,
        t.elapsed().as_secs_f32()
    );
}

fn find(p: Proc, needle: &str, o: &Opts) {
    let needles: Vec<(Enc, memchr::memmem::Finder)> = Enc::ALL
        .into_iter()
        .filter_map(|e| Some((e, memchr::memmem::Finder::new(&text::encode(needle, e)?).into_owned())))
        .collect();
    let mut count = 0;
    let res = p.scan(o.all, |base, data, limit, m| {
        for (enc, finder) in &needles {
            for off in finder.find_iter(data).take_while(|off| *off < limit) {
                count += 1;
                println!("{:012x} {:5} {} {}", base + off as u64, enc.name(), m.perms, m.path);
            }
        }
    });
    match res {
        Ok(stats) => eprintln!("{count} matches in {} MB", stats.bytes >> 20),
        Err(e) => die(&format!("scan failed: {e}")),
    }
}

fn read_text(p: &Proc, addr: u64, enc: Enc, buf: &mut [u8]) -> Option<String> {
    let n = p.read(addr, buf);
    text::decode_at(&buf[..n], enc)
}

struct Printer {
    clip: bool,
    recent: VecDeque<(String, Instant)>,
}

impl Printer {
    /// True if `text` is a piece of a longer line printed earlier (stale partial
    /// copies of old lines keep surfacing as memory gets reused).
    fn fragment(&self, text: &str) -> bool {
        self.recent.iter().any(|(s, _)| s.len() > text.len() && s.contains(text))
    }

    /// Prints a line unless the same text was just printed (several copies of a
    /// line usually live in memory at once).
    fn emit(&mut self, text: &str, addr: u64, enc: Enc, tag: &str) {
        let now = Instant::now();
        if self.fragment(text) || self.recent.iter().any(|(s, t)| s == text && now - *t < Duration::from_secs(2)) {
            return;
        }
        self.recent.push_back((text.to_string(), now));
        if self.recent.len() > HISTORY {
            self.recent.pop_front();
        }
        eprint!("\x1b[2m[{} {addr:x}{tag}]\x1b[0m ", enc.name());
        println!("{}", text.replace('\n', " "));
        let _ = std::io::stdout().flush();
        if self.clip {
            let _ = Command::new("wl-copy").arg("--").arg(text).status();
        }
    }
}

struct Track {
    addr: u64,
    enc: Enc,
    text: String,
    since: Instant,
    printed: String,
}

fn watch(p: Proc, addr: u64, enc: Enc, o: &Opts) {
    let rich = o.overlay || o.web || o.translate;
    let pipe = rich.then(|| Pipeline::start(p.pid, o));
    let mut out = Printer { clip: o.clip && !rich, recent: VecDeque::new() };
    let mut t = Track { addr, enc, text: String::new(), since: Instant::now(), printed: String::new() };
    let mut buf = vec![0u8; READ_LEN];
    loop {
        if !poll(&p, &mut t, &mut buf) {
            die("target process is gone");
        }
        if t.text != t.printed && t.since.elapsed() >= STABLE {
            t.printed = t.text.clone();
            if let Some(pipe) = &pipe {
                let now = Instant::now();
                let duplicate = out.fragment(&t.text) || out.recent.iter().any(|(s, at)| s == &t.text && now - *at < Duration::from_secs(2));
                if !duplicate && !pipe.quiet() {
                    out.recent.push_back((t.text.clone(), now));
                    if out.recent.len() > HISTORY {
                        out.recent.pop_front();
                    }
                    let passage = engines::Passage { speaker: None, lines: t.text.lines().map(str::to_string).collect(), raw: t.text.clone() };
                    pipe.emit("watch", None, passage, Vec::new(), Vec::new(), None);
                }
            } else {
                out.emit(&t.text, addr, enc, "");
            }
        }
        thread::sleep(TICK);
    }
}

/// Refreshes `t.text` from memory; false once the process no longer exists.
fn poll(p: &Proc, t: &mut Track, buf: &mut [u8]) -> bool {
    let cur = read_text(p, t.addr, t.enc, buf).unwrap_or_default();
    if cur != t.text {
        t.text = cur;
        t.since = Instant::now();
    }
    std::path::Path::new(&format!("/proc/{}", p.pid)).exists()
}

/// With no new passage for this long, the game's reading position is located
/// again in the background: it moves when a save is loaded or the game
/// returns to the title. The wait doubles up to the maximum while the reader
/// stays on one passage, so a slow reader does not cause constant rescans.
const RELOCATE_FIRST: Duration = Duration::from_secs(3);
const RELOCATE_MAX: Duration = Duration::from_secs(30);
/// One search in this many is a thorough one.
const THOROUGH_EVERY: u32 = 10;
/// How far a cell may advance at once and still look like someone reading,
/// and how many such steps in a row make an unrecognised cell believable.
const READER_STEP: usize = 8;
const STEPS_TO_TRUST: u32 = 2;
/// Upcoming passages translated together with the current one, so that they
/// are already cached when the reader gets there.
const LOOKAHEAD: usize = 12;
/// Earlier passages sent along for the model's reference.
const CONTEXT: usize = 8;
/// Pause after a translation request that failed.
const RETRY_AFTER: Duration = Duration::from_secs(5);

/// One passage sent to `translator_worker`, independent of how it was extracted.
struct TranslationJob {
    seq: u64,
    label: Option<usize>,
    current: translate::Line,
    /// Earlier passages when the extractor knows the script; empty for live
    /// streams, which use the worker's rolling history instead.
    context: Vec<String>,
    /// Upcoming passages to pre-translate when known; empty for live streams.
    lookahead: Vec<translate::Line>,
}

/// Output sink shared by engine profiles, live memory watches and OCR:
/// terminal, clipboard, web/overlay hub and background translation.
pub(crate) struct Pipeline {
    pub(crate) hub: web::Hub,
    pub(crate) pictures: Arc<ocr::Control>,
    jobs: Option<mpsc::Sender<TranslationJob>>,
    worker_service: Arc<std::sync::atomic::AtomicUsize>,
    clip: bool,
    raw: bool,
}

impl Pipeline {
    pub(crate) fn start(pid: u32, o: &Opts) -> Arc<Pipeline> {
        Self::start_with(pid, o, false)
    }

    pub(crate) fn start_with(pid: u32, o: &Opts, reading_ocr: bool) -> Arc<Pipeline> {
        use std::sync::atomic::AtomicUsize;
        let hub = web::Hub::default();
        if o.web {
            serve(&hub, o);
        }
        // while the reader has the text box read from pictures, other sources keep quiet
        let pictures = Arc::new(ocr::Control::default());
        let translator = o.translate.then(|| translate::Translator::new(&o.to, o.model.clone(), o.via)).and_then(|made| match made {
            Ok(translator) => Some(translator),
            // a key can be entered on the overlay, for the next run
            Err(e) if o.overlay => {
                hub.publish(explain::event("notice", &e));
                eprintln!("\x1b[33mnot translating: {e}\x1b[0m");
                None
            }
            Err(e) => die(&e),
        });
        let worker_service = Arc::new(AtomicUsize::new(usize::MAX));
        let jobs = translator.map(|translator| {
            eprintln!("translating with {}", translator.client.model);
            let idx = translate::SERVICES.iter().position(|k| k.service == translator.client.service).unwrap_or(usize::MAX);
            worker_service.store(idx, Ordering::Relaxed);
            translate::set_at_work(translator.client.service);
            let (tx, rx) = mpsc::channel();
            let hub = hub.clone();
            let to = o.to.clone();
            let tracked = worker_service.clone();
            thread::spawn(move || translator_worker_tracked(translator, to, hub, rx, tracked));
            tx
        });
        let pipe = Arc::new(Pipeline { hub: hub.clone(), pictures: pictures.clone(), jobs, worker_service, clip: o.clip, raw: o.raw });
        if o.overlay {
            overlay::start(hub, pid, pictures, ocr::Settings::of(o, Some(pipe.clone())), reading_ocr, o.web);
        }
        pipe
    }

    pub(crate) fn has_translator(&self) -> bool {
        self.jobs.is_some()
    }

    /// Restores the worker's active translation service badge after leaving
    /// one-shot Gemini Vision OCR.
    pub(crate) fn restore_service(&self) {
        if let Some(known) = translate::SERVICES.get(self.worker_service.load(Ordering::Relaxed)) {
            translate::set_at_work(known.service);
        }
    }

    fn quiet(&self) -> bool {
        self.pictures.on()
    }

    pub(crate) fn emit(
        &self,
        source: &str,
        index: Option<usize>,
        passage: engines::Passage,
        context: Vec<String>,
        lookahead: Vec<translate::Line>,
        next_lines: Option<Vec<String>>,
    ) {
        let seq = self.hub.next_seq();
        match index {
            Some(index) => eprintln!("\x1b[2m[#{index}]\x1b[0m"),
            None => eprintln!("\x1b[2m[{source}]\x1b[0m"),
        }
        if self.raw {
            println!("{}", passage.raw);
        } else {
            passage.speaker.iter().for_each(|name| println!("\x1b[1;33m{name}\x1b[0m"));
            passage.lines.iter().for_each(|l| println!("{l}"));
        }
        let _ = std::io::stdout().flush();
        let text = passage.lines.join("\n");
        if self.clip {
            let _ = Command::new("wl-copy").arg("--").arg(&text).status();
        }
        self.hub.publish(
            serde_json::json!({
                "type": "message", "seq": seq, "source": source, "index": index,
                "retranslatable": self.jobs.is_some(),
                "next_lines": next_lines,
                "name": passage.speaker, "lines": passage.lines, "translating": self.jobs.is_some(),
            })
            .to_string(),
        );
        if let Some(jobs) = &self.jobs {
            let current = translate::Line { speaker: passage.speaker, text };
            let _ = jobs.send(TranslationJob { seq, label: index, current, context, lookahead });
        }
    }
}

/// A cell that looks like a reading position, and what it has been doing.
struct Watch {
    cell: engines::Cell,
    /// `locate` itself vouched for this cell as the live state
    born_trusted: bool,
    seen: bool,
    reading: Option<usize>,
    /// last passage it pointed at, kept while it points at none
    passage: Option<usize>,
    /// consecutive small steps forward through the script
    steps: u32,
}

impl Watch {
    fn new(cell: engines::Cell) -> Watch {
        Watch { cell, born_trusted: cell.trusted, seen: false, reading: None, passage: None, steps: 0 }
    }
}

/// Follows candidate position cells, promoting untrusted ones once they step
/// like a reader and retiring stale ones when `locate` withdraws trust or
/// their memory goes away.
struct Tracker {
    cells: Vec<Watch>,
    last: Option<usize>,
    emitted: bool,
}

impl Tracker {
    fn new(initial: engines::Position) -> Tracker {
        Tracker { cells: initial.cells.into_iter().map(Watch::new).collect(), last: None, emitted: false }
    }

    fn following(&self) -> bool {
        self.cells.iter().any(|w| w.cell.trusted)
    }

    fn poll(&mut self, mut read: impl FnMut(u64) -> Option<usize>, debug: bool) -> Option<usize> {
        let trusted_count = self.cells.iter().filter(|w| w.cell.trusted).count();
        let mut next = None;
        for w in self.cells.iter_mut() {
            let now = read(w.cell.addr);
            if w.seen && now == w.reading {
                continue;
            }
            if debug {
                eprintln!("\x1b[2m  {:x} {} {:?} -> {now:?}\x1b[0m", w.cell.addr, if w.cell.trusted { "live" } else { "copy?" }, w.reading);
            }
            (w.seen, w.reading) = (true, now);
            let Some(index) = now else { continue };
            // A reader moves a few passages forward at a time; a buffer that
            // is being reused for something else jumps around.
            let forward = w.passage.is_some_and(|before| index > before && index - before <= READER_STEP);
            w.steps = if forward { w.steps + 1 } else { 0 };
            if !forward && !w.born_trusted && w.cell.trusted && trusted_count > 1 {
                w.cell.trusted = false;
            }
            w.passage = Some(index);
            if !w.cell.trusted && w.steps >= STEPS_TO_TRUST {
                w.cell.trusted = true;
                eprintln!("following reading position at {:x}", w.cell.addr);
            }
            if w.cell.trusted {
                next = Some(index);
            }
        }
        // Right after a load or reopen, live and copy cells may stand on the
        // same passage; show it once without marking the passive copies trusted.
        if next.is_none() && !self.emitted {
            let mut readings = self.cells.iter().filter_map(|w| w.reading);
            if let Some(first) = readings.next() {
                if readings.all(|r| r == first) {
                    next = Some(first);
                }
            }
        }
        let chosen = next.filter(|i| self.last != Some(*i))?;
        self.emitted = true;
        self.last = Some(chosen);
        Some(chosen)
    }

    fn merge(&mut self, found: engines::Position, mut readable: impl FnMut(u64) -> bool, debug: bool) {
        self.cells.retain(|w| readable(w.cell.addr));
        for cell in found.cells {
            if let Some(w) = self.cells.iter_mut().find(|w| w.cell.addr == cell.addr) {
                if cell.trusted && !w.cell.trusted {
                    w.cell.trusted = true;
                    w.born_trusted = true;
                    eprintln!("following reading position at {:x}", cell.addr);
                } else if !cell.trusted && w.born_trusted {
                    w.born_trusted = false;
                    w.cell.trusted = false;
                    w.steps = 0;
                }
            } else {
                if cell.trusted {
                    eprintln!("following reading position at {:x}", cell.addr);
                } else if debug {
                    eprintln!("\x1b[2m  {:x} found, not trusted yet\x1b[0m", cell.addr);
                }
                self.cells.push(Watch::new(cell));
            }
        }
    }
}

/// Engine-profile mode: follow the game's reading position and print each
/// passage as the game reaches it.
fn follow(p: Proc, engine: Arc<dyn Engine>, o: &Opts) {
    eprintln!("engine: {}, {} passages", engine.name(), engine.len());
    if o.debug {
        let dirs: Vec<String> = p.game_dirs().iter().map(|d| d.display().to_string()).collect();
        eprintln!("\x1b[2m  game files are looked for in: {}\x1b[0m", dirs.join(", "));
    }
    let pipe = Pipeline::start(p.pid, o);
    let mut tracker = Tracker::new(engine.locate(&p, true));
    match tracker.cells.iter().find(|w| w.cell.trusted) {
        Some(w) => eprintln!("following reading position at {:x}", w.cell.addr),
        None => eprintln!("waiting for the game to show text..."),
    }
    let mut relocating: Option<Receiver<engines::Position>> = None;
    let mut relocations = 0u32;
    let mut retry = RELOCATE_FIRST;
    let mut changed = Instant::now();
    loop {
        if !std::path::Path::new(&format!("/proc/{}", p.pid)).exists() {
            die("target process is gone");
        }
        if let Some(index) = tracker.poll(|addr| engine.read(&p, addr), o.debug) {
            if !pipe.quiet() {
                changed = Instant::now();
                retry = RELOCATE_FIRST;
                let passage = engine.passage(index);
                let context: Vec<String> = (index.saturating_sub(CONTEXT)..index).map(|i| engine.passage(i).lines.join("\n")).collect();
                let lookahead: Vec<translate::Line> = (index + 1..engine.len().min(index + 1 + LOOKAHEAD))
                    .map(|i| {
                        let p = engine.passage(i);
                        translate::Line { speaker: p.speaker, text: p.lines.join("\n") }
                    })
                    .collect();
                let next_lines = (index + 1 < engine.len())
                    .then(|| engine.passage(index + 1).lines)
                    .filter(|lines| {
                        lines.iter().map(|line| line.chars().count()).sum::<usize>() <= 160
                            && !lines.iter().any(|line| line.starts_with('▶'))
                    });
                pipe.emit("profile", Some(index), passage, context, lookahead, next_lines);
            } else {
                // Keep `last` open while OCR is temporarily active so resuming profile mode can emit again.
                tracker.last = None;
            }
        }

        let following = tracker.following();
        match relocating.as_ref().map(|rx| rx.try_recv()) {
            Some(Ok(found)) => {
                relocating = None;
                changed = Instant::now();
                retry = (retry * 2).min(RELOCATE_MAX);
                tracker.merge(found, |addr| p.read(addr, &mut [0u8; 1]) == 1, o.debug);
            }
            Some(Err(TryRecvError::Disconnected)) => relocating = None,
            Some(Err(TryRecvError::Empty)) => {}
            // with nothing to follow, keep looking without pause
            None if !following || changed.elapsed() >= retry => {
                relocations += 1;
                let thorough = relocations.is_multiple_of(THOROUGH_EVERY);
                let (tx, rx) = mpsc::channel();
                let (engine, pid) = (engine.clone(), p.pid);
                thread::spawn(move || {
                    if let Ok(p) = Proc::open(pid) {
                        let _ = tx.send(engine.locate(&p, thorough));
                    }
                });
                relocating = Some(rx);
            }
            None => {}
        }
        thread::sleep(TICK);
    }
}

/// Translates passages as they are shown, off the polling thread. A passage
/// (a few sentences by one speaker) is translated as a whole: the sentences
/// lean on each other too much to be translated one at a time.
///
/// Requests run on their own thread and reach ahead of the reader when
/// upcoming lines are supplied: a new one is started while half of the
/// lookahead is still cached, so that a translation is normally there by the
/// time its passage is shown. Live streams without lookahead translate each
/// passage as it arrives, using a rolling window of earlier passages as context.
#[cfg(test)]
fn translator_worker(t: translate::Translator, o_to: String, hub: web::Hub, jobs: Receiver<TranslationJob>) {
    translator_worker_tracked(t, o_to, hub, jobs, Arc::new(std::sync::atomic::AtomicUsize::new(usize::MAX)));
}

fn translator_worker_tracked(
    t: translate::Translator,
    o_to: String,
    hub: web::Hub,
    jobs: Receiver<TranslationJob>,
    tracked_service: Arc<std::sync::atomic::AtomicUsize>,
) {
    use std::sync::atomic::AtomicUsize;
    use std::sync::Mutex;

    let mut client = t.client.clone();
    let mut setups = translate::saves();
    let t = Arc::new(Mutex::new(t));
    let fetching = Arc::new(AtomicBool::new(false));
    // Passages asked for at once. A request that fails for what it holds
    // (a passage the service will not translate) is sent again in halves,
    // which finds the passage at fault while the others get translated.
    let batch = Arc::new(AtomicUsize::new(LOOKAHEAD + 1));
    // shown passages still waiting for their translation: (seq, label, line)
    let mut waiting: VecDeque<(u64, Option<usize>, translate::Line)> = VecDeque::new();
    let mut history: VecDeque<String> = VecDeque::new();
    let mut newest = 0;
    let mut latest: Option<(translate::Line, Vec<String>, Vec<translate::Line>)> = None;
    // a passage the reader has asked to have translated anew
    let mut redo: Option<translate::Line> = None;
    loop {
        // the reader has set translation up anew on the overlay: go by that from here on
        if setups != translate::saves() {
            setups = translate::saves();
            match translate::Client::new(&o_to, None, None) {
                Ok(new) => {
                    eprintln!("translating with {} ({})", new.model, new.service.known().label);
                    let idx = translate::SERVICES.iter().position(|k| k.service == new.service).unwrap_or(usize::MAX);
                    tracked_service.store(idx, Ordering::Relaxed);
                    translate::set_at_work(new.service);
                    client = new;
                }
                Err(e) => hub.publish(explain::event("notice", &e)),
            }
        }
        match jobs.recv_timeout(TICK) {
            Ok(job) => {
                newest = job.seq;
                let context = if !job.context.is_empty() { job.context } else { history.iter().cloned().collect() };
                if history.back() != Some(&job.current.text) {
                    history.push_back(job.current.text.clone());
                    if history.len() > CONTEXT {
                        history.pop_front();
                    }
                }
                latest = Some((job.current.clone(), context, job.lookahead));
                waiting.push_back((job.seq, job.label, job.current));
                // when the reader is skipping ahead, only the newest passages matter
                while waiting.len() > 4 {
                    waiting.pop_front();
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        for (seq, line) in translate::redos() {
            t.lock().unwrap().forget(&line.text);
            let label = waiting.iter().find(|(s, _, _)| *s == seq).and_then(|(_, l, _)| *l);
            waiting.retain(|(s, _, _)| *s != seq);
            waiting.push_back((seq, label, line.clone()));
            redo = Some(line);
        }

        waiting.retain(|(seq, label, line)| {
            let (translation, google) = {
                let t = t.lock().unwrap();
                let Some(translation) = t.cached(&line.text).cloned() else { return true };
                (translation, t.by_google(&line.text))
            };
            // a translation that comes after its passage has scrolled by says which one it is for
            let late = match (*seq == newest, label) {
                (true, _) => String::new(),
                (false, Some(index)) => format!("\x1b[2m#{index}\x1b[0m "),
                (false, None) => "\x1b[2m(earlier)\x1b[0m ".to_string(),
            };
            println!("{late}\x1b[36m{translation}\x1b[0m");
            let _ = std::io::stdout().flush();
            let via = if google { "google" } else { client.service.known().id };
            hub.publish(serde_json::json!({"type": "translation", "seq": seq, "tr": translation, "via": via}).to_string());
            false
        });

        // a passage asked for anew goes alone and first; else top up from
        // the newest passage seen, whether or not it is still waiting
        if redo.as_ref().is_some_and(|line| t.lock().unwrap().cached(&line.text).is_some()) {
            redo = None;
        }
        let (mut missing, context, current) = match &redo {
            Some(line) => {
                let context = latest.as_ref().map(|(_, c, _)| c.clone()).unwrap_or_else(|| history.iter().cloned().collect());
                (vec![line.clone()], context, line.clone())
            }
            None => {
                let Some((current, context, lookahead)) = &latest else { continue };
                let cached = t.lock().unwrap();
                let missing: Vec<translate::Line> = std::iter::once(current)
                    .chain(lookahead.iter())
                    .filter(|l| cached.cached(&l.text).is_none())
                    .cloned()
                    .collect();
                (missing, context.clone(), current.clone())
            }
        };
        let urgent = redo.is_some() || waiting.iter().any(|(_, _, l)| l.text == current.text);
        if missing.is_empty() || !(urgent || missing.len() > LOOKAHEAD / 2) || fetching.swap(true, Ordering::SeqCst) {
            continue;
        }
        missing.truncate(batch.load(Ordering::SeqCst));
        let only = urgent.then_some(current);
        let (client, t, fetching, batch, hub) = (client.clone(), t.clone(), fetching.clone(), batch.clone(), hub.clone());
        thread::spawn(move || {
            let result = match client.translate(&context, &missing) {
                Ok(translated) => Ok((missing, translated)),
                Err(e) => {
                    eprintln!("\x1b[33mtranslation failed: {e}\x1b[0m");
                    let lasting = translate::lasting(&e);
                    if lasting && missing.len() > 1 {
                        let half = missing.len() / 2;
                        eprintln!("\x1b[33masking for {half} passages at a time, to find the one the service will not take\x1b[0m");
                        batch.store(half, Ordering::SeqCst);
                        fetching.store(false, Ordering::SeqCst);
                        return;
                    }
                    // A passage the service will not take goes to Google for
                    // good. When the service is out, Google translates the
                    // passage being read for now, so that the reader is not
                    // kept waiting.
                    let instead = if lasting { Some(missing) } else { only.map(|only| vec![only]) };
                    let mut result = Err(e.clone());
                    if let Some(lines) = instead.filter(|_| client.service != translate::Service::Google) {
                        result = client.google(&lines).map(|tr| (lines, (tr, translate::Via::Google)));
                        match &result {
                            Ok(_) => eprintln!("\x1b[33mthis passage is translated by Google instead\x1b[0m"),
                            Err(e) => eprintln!("\x1b[33mGoogle failed as well: {e}\x1b[0m"),
                        }
                    }
                    // said beside the passage if something has translated it, else in its
                    // place; a passage not yet shown that was put right is not spoken of
                    if urgent || !lasting || result.is_err() {
                        let kind = if urgent && result.is_err() { "notice" } else { "hint" };
                        hub.publish(explain::event(kind, &e));
                    }
                    if e.contains("429") {
                        thread::sleep(Duration::from_secs(30));
                    }
                    result
                }
            };
            match result {
                Ok((lines, (translations, via))) => {
                    if via == translate::Via::Model {
                        let grown = (batch.load(Ordering::SeqCst) * 2).min(LOOKAHEAD + 1);
                        batch.store(grown, Ordering::SeqCst);
                    }
                    t.lock().unwrap().store(&lines, translations, via);
                }
                // do not ask again at once: the loop would retry every tick
                Err(_) => thread::sleep(RETRY_AFTER),
            }
            fetching.store(false, Ordering::SeqCst);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_guarded_panic_gives_none() {
        assert_eq!(guarded(|| 1), Some(1));
        assert_eq!(guarded(|| -> u32 { panic!("expected") }), None);
        assert!(!GUARDED.get());
    }

    #[test]
    fn tracker_shows_unanimous_passage_without_trusting_passive_copies() {
        let mut tracker = Tracker::new(engines::Position {
            cells: vec![engines::Cell { addr: 1, trusted: false }, engines::Cell { addr: 2, trusted: false }],
        });
        // Live cell (1) and save-state copy (2) stand on the same passage right after load.
        assert_eq!(tracker.poll(|_| Some(100), false), Some(100));
        assert!(!tracker.following(), "Passive copies must not become permanently trusted");
        // Live cell advances twice; copy stays at 100.
        assert_eq!(tracker.poll(|a| Some(if a == 1 { 101 } else { 100 }), false), None);
        assert_eq!(tracker.poll(|a| Some(if a == 1 { 102 } else { 100 }), false), Some(102));
        assert!(tracker.cells[0].cell.trusted && !tracker.cells[1].cell.trusted);
        // Saving updates the copy cell to an unrelated/old passage: must be ignored.
        assert_eq!(tracker.poll(|a| Some(if a == 1 { 102 } else { 55 }), false), None);
    }

    #[test]
    fn tracker_retires_withdrawn_and_unmapped_cells_while_keeping_engine_jumps() {
        let mut tracker = Tracker::new(engines::Position { cells: vec![engines::Cell { addr: 10, trusted: true }] });
        assert_eq!(tracker.poll(|_| Some(300), false), Some(300));
        // An engine-trusted VM jumping on a choice branch or load save emits at once.
        assert_eq!(tracker.poll(|_| Some(40), false), Some(40));
        // Relocation reports cell 10 is no longer the live slot, cell 20 is, and cell 30 was unmapped.
        tracker.cells.push(Watch::new(engines::Cell { addr: 30, trusted: false }));
        tracker.merge(
            engines::Position { cells: vec![engines::Cell { addr: 10, trusted: false }, engines::Cell { addr: 20, trusted: true }] },
            |addr| addr != 30,
            false,
        );
        assert_eq!(tracker.cells.len(), 2);
        assert!(!tracker.cells[0].cell.trusted && tracker.cells[1].cell.trusted);
        assert_eq!(tracker.poll(|a| Some(if a == 10 { 999 } else { 41 }), false), Some(41));
    }

    #[test]
    fn translator_worker_serves_live_streams_lookahead_and_retranslation_without_an_engine() {
        use std::io::{BufRead, BufReader, Read};
        use std::net::TcpListener;
        use std::sync::Mutex;

        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let base = format!("http://{}/v1", listener.local_addr().unwrap());
        let seen: Arc<Mutex<Vec<serde_json::Value>>> = Arc::default();
        let stop = Arc::new(AtomicBool::new(false));
        let (recorded, quit) = (seen.clone(), stop.clone());
        thread::spawn(move || {
            let mut turn = 0usize;
            while !quit.load(Ordering::Relaxed) {
                let Ok((mut socket, _)) = listener.accept() else {
                    thread::sleep(Duration::from_millis(5));
                    continue;
                };
                turn += 1;
                let mut reader = BufReader::new(socket.try_clone().unwrap());
                let mut length = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap() == 0 || line.trim().is_empty() {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':') {
                        if k.eq_ignore_ascii_case("content-length") {
                            length = v.trim().parse().unwrap();
                        }
                    }
                }
                let mut body = vec![0u8; length];
                reader.read_exact(&mut body).unwrap();
                let req: serde_json::Value = serde_json::from_slice(&body).unwrap();
                let prompt: serde_json::Value = serde_json::from_str(req["messages"][1]["content"].as_str().unwrap()).unwrap();
                recorded.lock().unwrap().push(prompt.clone());
                let outs: Vec<String> = prompt["lines"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|l| format!("vi-{turn}:{}", l["text"].as_str().unwrap()))
                    .collect();
                let reply = serde_json::json!({"choices": [{"message": {"content": serde_json::to_string(&outs).unwrap()}}]}).to_string();
                let _ = write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len());
            }
        });

        let cache = std::env::temp_dir().join(format!("vntext-tr-worker-{}.tsv", std::process::id()));
        let _ = std::fs::remove_file(&cache);
        let hub = web::Hub::default();
        let events = hub.subscribe();
        let (tx, rx) = mpsc::channel();
        let translator = translate::Translator::local_for_test(base, cache.clone());
        let handle = thread::spawn({
            let hub = hub.clone();
            move || translator_worker(translator, "vi".to_string(), hub, rx)
        });

        let next_translation = || -> serde_json::Value {
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if let Ok(raw) = events.recv_timeout(Duration::from_millis(50)) {
                    let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
                    if v["type"] == "translation" {
                        return v;
                    }
                }
            }
            panic!("timed out waiting for translation event");
        };

        // 1. Live stream without an Engine: second line receives the first line as rolling context.
        let first = translate::Line { speaker: Some("A".to_string()), text: "一".to_string() };
        tx.send(TranslationJob { seq: 1, label: None, current: first.clone(), context: Vec::new(), lookahead: Vec::new() }).unwrap();
        assert_eq!(next_translation()["tr"], "vi-1:一");

        let second = translate::Line { speaker: None, text: "二".to_string() };
        let third = translate::Line { speaker: None, text: "三".to_string() };
        tx.send(TranslationJob { seq: 2, label: None, current: second, context: Vec::new(), lookahead: vec![third.clone()] }).unwrap();
        assert_eq!(next_translation()["tr"], "vi-2:二");
        assert_eq!(seen.lock().unwrap()[1]["previous_lines"], serde_json::json!(["一"]));

        // 2. Lookahead pre-cached `third`, so showing `third` needs no extra HTTP request.
        tx.send(TranslationJob { seq: 3, label: Some(2), current: third, context: vec!["一".to_string(), "二".to_string()], lookahead: Vec::new() }).unwrap();
        assert_eq!(next_translation()["tr"], "vi-2:三");
        assert_eq!(seen.lock().unwrap().len(), 2);

        // 3. Retranslation works by Line alone, without any Engine reference.
        translate::redo(1, first);
        assert_eq!(next_translation()["tr"], "vi-3:一");

        drop(tx);
        stop.store(true, Ordering::Relaxed);
        handle.join().unwrap();
        let _ = std::fs::remove_file(&cache);
    }
}

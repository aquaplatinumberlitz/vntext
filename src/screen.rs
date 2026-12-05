//! Where a game's window is and pictures of a part of it, made as small as
//! they can be while their text stays readable. An X11 window is asked of
//! the X server; a window of another kind (a Wayland window) is asked of
//! KWin, the only compositor that is asked here.

use std::cell::{Cell, OnceCell};
use std::sync::Arc;
use std::time::{Duration, Instant};

use x11rb::connection::Connection;
use x11rb::protocol::res;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt, ImageFormat, MapState, Window};
use x11rb::rust_connection::RustConnection;
#[cfg(target_os = "linux")]
use x11rb::rust_connection::DefaultStream;
#[cfg(target_os = "linux")]
use x11rb::reexports::x11rb_protocol::{parse_display, xauth};

use crate::kwin::{self, Kwin};

/// Shades of grey kept: what four bits a pixel hold.
const SHADES: u32 = 16;
/// A picture wider than this is shrunk by a whole factor.
const MAX_WIDTH: usize = 1024;
/// How deep below the root a game's own window is looked for.
const DEPTH: u32 = 3;

/// A window, by the number the X server or KWin gives it.
#[derive(Clone, PartialEq, Debug)]
pub enum WindowId {
    X11(Window),
    Kwin(String),
}

/// What is asked of the desktop about a game's window.
pub trait Screen {
    /// The largest window on screen that belongs to the process.
    fn window_of(&self, pid: u32) -> Option<WindowId>;
    /// Where the window is on screen, as `x, y, width, height`; `None` while
    /// it is not shown.
    fn placement(&self, window: &WindowId) -> Option<(i32, i32, i32, i32)>;
    /// Whether the window that has the keyboard is one of the process.
    fn active_is(&self, pid: u32) -> bool;
    /// Where the pointer is in the window, in fractions of its size; `None`
    /// where that cannot be told.
    fn pointer(&self, window: &WindowId) -> Option<(f64, f64)>;
    /// The region of the window as it looks now. `None` while the window
    /// cannot be read, as when it is minimised.
    fn grab(&self, window: &WindowId, region: Region) -> Option<Picture>;
    /// Why the last picture asked for was not taken, where that is told.
    fn refused(&self, _: &WindowId) -> Option<String> {
        None
    }
    /// How often the window is looked at for the text box to be read.
    fn interval(&self, _: &WindowId) -> Duration {
        Duration::from_millis(150)
    }
}

/// How long a game is looked for among the X11 windows before KWin is
/// asked, so that a game with an X11 window never has KWin meddle.
const X11_FIRST: Duration = Duration::from_secs(2);

pub struct X11 {
    conn: RustConnection,
    root: Window,
}

/// A part of a window, in fractions of its width and height.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Region {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

/// A picture of the text box: 16 shades of grey shrunk to `MAX_WIDTH` for
/// telling changes and sending to Gemini, plus the full-size BGR pixels for
/// local OCR.
#[derive(Clone, PartialEq, Debug)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub shades: Vec<u8>,
    pub raw_width: usize,
    pub raw_height: usize,
    pub bgr: Vec<u8>,
}

/// A window of the desktop, as the launcher shows it.
#[derive(Clone, PartialEq, Debug)]
pub struct Listed {
    pub window: Window,
    pub pid: u32,
    pub title: String,
    pub area: u32,
}

/// One window for each process, the largest, in the order they first appear;
/// the windows of `me` and of no known process are left out.
pub fn by_process(windows: Vec<Listed>, me: u32) -> Vec<Listed> {
    let mut kept: Vec<Listed> = Vec::new();
    for window in windows.into_iter().filter(|w| w.pid != 0 && w.pid != me) {
        match kept.iter_mut().find(|k| k.pid == window.pid) {
            Some(known) if window.area > known.area => *known = window,
            Some(_) => {}
            None => kept.push(window),
        }
    }
    kept
}

impl X11 {
    pub fn open() -> Result<X11, String> {
        let (conn, screen) = match x11rb::connect(None) {
            Ok(connected) => connected,
            #[cfg(target_os = "linux")]
            Err(original) => abstract_x11(None).map_err(|fallback| {
                format!("cannot reach the X server: {original}; local abstract socket: {fallback}")
            })?,
            #[cfg(not(target_os = "linux"))]
            Err(error) => return Err(format!("cannot reach the X server: {error}")),
        };
        let root = conn.setup().roots[screen].root;
        Ok(X11 { conn, root })
    }

    /// The windows the window manager lists, with the process each belongs to.
    pub fn windows(&self) -> Vec<Listed> {
        let Some(listed) = self.atom(b"_NET_CLIENT_LIST").and_then(|list| self.conn.get_property(false, self.root, list, AtomEnum::WINDOW, 0, 4096).ok()?.reply().ok()) else {
            return Vec::new();
        };
        let ids: Vec<Window> = listed.value32().map(|ids| ids.collect()).unwrap_or_default();
        ids.into_iter()
            .filter_map(|window| {
                let pid = self.pid_of(window)?;
                let (width, height) = self.size(window)?;
                Some(Listed { window, pid, title: self.title(window), area: width as u32 * height as u32 })
            })
            .collect()
    }

    fn atom(&self, name: &[u8]) -> Option<u32> {
        Some(self.conn.intern_atom(false, name).ok()?.reply().ok()?.atom)
    }

    /// The window's title: the UTF-8 one if it has it, else the old Latin-1 one.
    fn title(&self, window: Window) -> String {
        let read = |property: &[u8], kind: Option<u32>| {
            let property = self.atom(property)?;
            let value = self.conn.get_property(false, window, property, kind?, 0, 256).ok()?.reply().ok()?;
            Some(value.value).filter(|v| !v.is_empty())
        };
        match read(b"_NET_WM_NAME", self.atom(b"UTF8_STRING")) {
            Some(utf8) => String::from_utf8_lossy(&utf8).into_owned(),
            None => read(b"WM_NAME", Some(AtomEnum::STRING.into())).map(|latin| latin.iter().map(|b| *b as char).collect()).unwrap_or_default(),
        }
    }

    /// The largest window on screen that belongs to the process.
    fn window_of_pid(&self, pid: u32) -> Option<Window> {
        let mut best: Option<(u32, Window)> = None;
        let mut level = vec![self.root];
        for _ in 0..DEPTH {
            let mut next = Vec::new();
            for window in level {
                let Some(tree) = self.conn.query_tree(window).ok().and_then(|c| c.reply().ok()) else { continue };
                for child in tree.children {
                    next.push(child);
                    if self.pid_of(child) != Some(pid) {
                        continue;
                    }
                    let shown = self.conn.get_window_attributes(child).ok().and_then(|c| c.reply().ok());
                    let Some((width, height)) = self.size(child) else { continue };
                    let area = width as u32 * height as u32;
                    if shown.is_some_and(|a| a.map_state == MapState::VIEWABLE) && best.is_none_or(|b| area > b.0) {
                        best = Some((area, child));
                    }
                }
            }
            level = next;
        }
        best.map(|b| b.1)
    }

    fn number(&self, window: Window, property: &[u8], kind: AtomEnum) -> Option<u32> {
        let property = self.conn.intern_atom(false, property).ok()?.reply().ok()?.atom;
        let value = self.conn.get_property(false, window, property, kind, 0, 1).ok()?.reply().ok()?;
        let number = value.value32()?.next();
        number
    }

    /// The process a window belongs to: the one the window names, or, for a
    /// program that names none (Ryujinx is one), the one the X server knows
    /// to be at the other end of the connection the window was made on.
    fn pid_of(&self, window: Window) -> Option<u32> {
        if let Some(pid) = self.number(window, b"_NET_WM_PID", AtomEnum::CARDINAL) {
            return Some(pid);
        }
        let asked = [res::ClientIdSpec { client: window, mask: res::ClientIdMask::LOCAL_CLIENT_PID }];
        let reply = res::query_client_ids(&self.conn, &asked).ok()?.reply().ok()?;
        reply.ids.iter().find(|id| id.spec.mask.contains(res::ClientIdMask::LOCAL_CLIENT_PID)).and_then(|id| id.value.first().copied())
    }

    /// The process whose window has the keyboard, if it is an X11 window.
    fn active_pid(&self) -> Option<u32> {
        let active = self.number(self.root, b"_NET_ACTIVE_WINDOW", AtomEnum::WINDOW).filter(|w| *w != 0)?;
        self.pid_of(active)
    }

    /// Where the window is on screen, as `x, y, width, height`; `None` while
    /// it is not shown.
    fn placement_of(&self, window: Window) -> Option<(i32, i32, i32, i32)> {
        let shown = self.conn.get_window_attributes(window).ok()?.reply().ok()?;
        if shown.map_state != MapState::VIEWABLE {
            return None;
        }
        let (width, height) = self.size(window)?;
        let corner = self.conn.translate_coordinates(window, self.root, 0, 0).ok()?.reply().ok()?;
        Some((corner.dst_x as i32, corner.dst_y as i32, width as i32, height as i32))
    }

    fn size(&self, window: Window) -> Option<(u16, u16)> {
        let geometry = self.conn.get_geometry(window).ok()?.reply().ok()?;
        Some((geometry.width, geometry.height))
    }

    /// Where the pointer is in the window, in fractions of its size.
    fn pointer_in(&self, window: Window) -> Option<(f64, f64)> {
        let pointer = self.conn.query_pointer(window).ok()?.reply().ok()?;
        let (width, height) = self.size(window)?;
        let (x, y) = (pointer.win_x as f64 / width as f64, pointer.win_y as f64 / height as f64);
        ((0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y)).then_some((x, y))
    }

    /// The region of the window as it looks now. `None` while the window
    /// cannot be read, as when it is minimised.
    fn grab_from(&self, window: Window, region: Region) -> Option<Picture> {
        let (width, height) = self.size(window)?;
        let (x, y) = ((region.left * width as f64) as i16, (region.top * height as f64) as i16);
        let w = ((region.right - region.left) * width as f64) as u16;
        let h = ((region.bottom - region.top) * height as f64) as u16;
        if w == 0 || h == 0 {
            return None;
        }
        let image = self.conn.get_image(ImageFormat::Z_PIXMAP, window, x, y, w, h, !0).ok()?.reply().ok()?;
        let (w, h) = (w as usize, h as usize);
        // four bytes a pixel: blue, green, red and one unused
        if image.data.len() != w * h * 4 {
            return None;
        }
        let mut bgr = Vec::with_capacity(w * h * 3);
        for p in image.data.chunks_exact(4) {
            bgr.extend_from_slice(&p[..3]);
        }
        Some(Picture::from_bgr(bgr, w, h))
    }
}

/// XWayland can still listen in Linux's abstract namespace after its socket
/// file was removed. Use the same display and Xauthority, never disable auth
/// or redirect a requested remote display to the local desktop.
#[cfg(target_os = "linux")]
fn abstract_x11(display: Option<&str>) -> Result<(RustConnection, usize), String> {
    use std::os::linux::net::SocketAddrExt;
    use std::os::unix::net::{SocketAddr, UnixStream};
    let parsed = parse_display::parse_display(display).map_err(|e| e.to_string())?;
    let path = abstract_path(&parsed).ok_or("not a local Unix display")?;
    let address = SocketAddr::from_abstract_name(path.as_bytes()).map_err(|e| e.to_string())?;
    let socket = UnixStream::connect_addr(&address).map_err(|e| e.to_string())?;
    let (stream, (family, peer)) = DefaultStream::from_unix_stream(socket).map_err(|e| e.to_string())?;
    let (auth_name, auth_data) = xauth::get_auth(family, &peer, parsed.display)
        .map_err(|e| format!("cannot read Xauthority: {e}"))?.unwrap_or_default();
    let screen = usize::from(parsed.screen);
    let connection = RustConnection::connect_to_stream_with_auth_info(stream, screen, auth_name, auth_data)
        .map_err(|e| e.to_string())?;
    Ok((connection, screen))
}

#[cfg(target_os = "linux")]
fn abstract_path(display: &parse_display::ParsedDisplay) -> Option<String> {
    display.connect_instruction().find_map(|address| match address {
        parse_display::ConnectAddress::Socket(path) => Some(path),
        _ => None,
    })
}

impl Screen for X11 {
    fn window_of(&self, pid: u32) -> Option<WindowId> {
        self.window_of_pid(pid).map(WindowId::X11)
    }

    fn placement(&self, window: &WindowId) -> Option<(i32, i32, i32, i32)> {
        match window {
            WindowId::X11(window) => self.placement_of(*window),
            WindowId::Kwin(_) => None,
        }
    }

    fn active_is(&self, pid: u32) -> bool {
        self.active_pid() == Some(pid)
    }

    fn pointer(&self, window: &WindowId) -> Option<(f64, f64)> {
        match window {
            WindowId::X11(window) => self.pointer_in(*window),
            WindowId::Kwin(_) => None,
        }
    }

    fn grab(&self, window: &WindowId, region: Region) -> Option<Picture> {
        match window {
            WindowId::X11(window) => self.grab_from(*window, region),
            WindowId::Kwin(_) => None,
        }
    }
}

/// Windows as KWin tells of them.
struct KwinScreen(Arc<Kwin>);

impl Screen for KwinScreen {
    fn window_of(&self, pid: u32) -> Option<WindowId> {
        self.0.window_of(pid).map(WindowId::Kwin)
    }

    fn placement(&self, window: &WindowId) -> Option<(i32, i32, i32, i32)> {
        match window {
            WindowId::Kwin(id) => self.0.placement(id),
            WindowId::X11(_) => None,
        }
    }

    fn active_is(&self, pid: u32) -> bool {
        self.0.active_is(pid)
    }

    /// KWin does not say where the pointer is.
    fn pointer(&self, _: &WindowId) -> Option<(f64, f64)> {
        None
    }

    fn grab(&self, window: &WindowId, region: Region) -> Option<Picture> {
        match window {
            WindowId::Kwin(id) => self.0.grab(id, region),
            WindowId::X11(_) => None,
        }
    }

    fn interval(&self, _: &WindowId) -> Duration {
        kwin::INTERVAL
    }

    fn refused(&self, _: &WindowId) -> Option<String> {
        self.0.refused()
    }
}

/// X11 windows first. A window that is not found there is asked of KWin,
/// once the X11 windows have been looked through for a while.
struct Both {
    x11: X11,
    kwin: OnceCell<Option<KwinScreen>>,
    /// since when no X11 window of the game has been found
    missing: Cell<Option<Instant>>,
}

impl Both {
    /// KWin's side, started the first time it is wanted.
    fn kwin(&self) -> Option<&KwinScreen> {
        self.kwin
            .get_or_init(|| match Kwin::shared() {
                Ok(kwin) => Some(KwinScreen(kwin)),
                Err(e) => {
                    eprintln!("\x1b[33mno window of this game on X11, and KWin cannot be asked: {e}\x1b[0m");
                    None
                }
            })
            .as_ref()
    }

    /// KWin's side, if it was ever started: a window of KWin's is known only then.
    fn started(&self) -> Option<&KwinScreen> {
        self.kwin.get().and_then(Option::as_ref)
    }
}

impl Screen for Both {
    fn window_of(&self, pid: u32) -> Option<WindowId> {
        if let Some(window) = self.x11.window_of(pid) {
            self.missing.set(None);
            return Some(window);
        }
        let since = self.missing.get().unwrap_or_else(|| {
            let now = Instant::now();
            self.missing.set(Some(now));
            now
        });
        if since.elapsed() < X11_FIRST {
            return None;
        }
        self.kwin()?.window_of(pid)
    }

    fn placement(&self, window: &WindowId) -> Option<(i32, i32, i32, i32)> {
        match window {
            WindowId::X11(_) => self.x11.placement(window),
            WindowId::Kwin(_) => self.started()?.placement(window),
        }
    }

    fn active_is(&self, pid: u32) -> bool {
        self.x11.active_is(pid) || self.started().is_some_and(|k| k.active_is(pid))
    }

    fn pointer(&self, window: &WindowId) -> Option<(f64, f64)> {
        self.x11.pointer(window)
    }

    fn grab(&self, window: &WindowId, region: Region) -> Option<Picture> {
        match window {
            WindowId::X11(_) => self.x11.grab(window, region),
            WindowId::Kwin(_) => self.started()?.grab(window, region),
        }
    }

    fn interval(&self, window: &WindowId) -> Duration {
        match window {
            WindowId::X11(_) => self.x11.interval(window),
            WindowId::Kwin(_) => kwin::INTERVAL,
        }
    }

    fn refused(&self, window: &WindowId) -> Option<String> {
        match window {
            WindowId::X11(_) => None,
            WindowId::Kwin(_) => self.started()?.refused(window),
        }
    }
}

/// The windows KWin shows of the processes named: those of games that Wine
/// draws with its Wayland driver, which the X server knows nothing of.
/// Nothing where KWin cannot be asked.
pub fn wayland_windows(pids: &[u32]) -> Vec<Listed> {
    if pids.is_empty() || !is_kde() {
        return Vec::new();
    }
    Kwin::shared().map(|kwin| kwin.listed(pids)).unwrap_or_default()
}

/// Extracts a 16-digit Switch title id (`0100...`) from an emulator window's title.
pub fn title_id(title: &str) -> Option<String> {
    title.split(|c: char| !c.is_ascii_hexdigit()).find(|s| s.len() == 16 && s.starts_with("0100")).map(str::to_uppercase)
}

/// Title of the largest window of `pid`, reusing `x11` and falling back to KWin on KDE.
pub fn title_of(pid: u32, x11: &mut Option<X11>) -> Option<String> {
    if x11.is_none() {
        *x11 = X11::open().ok();
    }
    if let Some(found) = x11.as_ref().and_then(|x| by_process(x.windows(), 0).into_iter().find(|w| w.pid == pid)) {
        if !found.title.is_empty() {
            return Some(found.title);
        }
    }
    wayland_windows(&[pid]).into_iter().max_by_key(|w| w.area).map(|w| w.title).filter(|t| !t.is_empty())
}

/// Key under which a game's look and OCR text box are saved: the process name,
/// or `Ryujinx/<title-id>` when Ryujinx names the Switch game in its window title.
pub fn game_id(pid: u32) -> String {
    let name = crate::mem::name(pid);
    if !name.eq_ignore_ascii_case("ryujinx") {
        return name;
    }
    let mut x11 = None;
    title_of(pid, &mut x11).as_deref().and_then(title_id).map_or(name, |id| format!("Ryujinx/{id}"))
}

/// The way to ask the desktop about windows. By default the X server, and
/// KWin for what the X server does not have (on KDE); `VNTEXT_SCREEN=kwin`
/// has KWin asked about everything, `VNTEXT_SCREEN=x11` the X server alone.
pub fn open() -> Result<Box<dyn Screen>, String> {
    let kwin = || Kwin::shared().map(|kwin| Box::new(KwinScreen(kwin)) as Box<dyn Screen>);
    match std::env::var("VNTEXT_SCREEN").as_deref() {
        Ok("kwin") => kwin(),
        Ok("x11") => Ok(Box::new(X11::open()?)),
        _ => match (X11::open(), is_kde()) {
            (Ok(x11), true) => Ok(Box::new(Both { x11, kwin: OnceCell::new(), missing: Cell::new(None) })),
            (Ok(x11), false) => Ok(Box::new(x11)),
            (Err(_), true) => kwin(),
            (Err(e), false) => Err(e),
        },
    }
}

fn is_kde() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.split(':').any(|d| d.eq_ignore_ascii_case("kde")))
}

impl Picture {
    /// Keeps the full-size BGR pixels for local OCR alongside the shrunk
    /// 16-shade grey copy used to detect changes and build compact PNGs.
    pub fn from_bgr(bgr: Vec<u8>, width: usize, height: usize) -> Picture {
        let grey: Vec<u8> = bgr.chunks_exact(3).map(|p| ((p[2] as u32 * 77 + p[1] as u32 * 150 + p[0] as u32 * 29) >> 8) as u8).collect();
        let mut picture = Picture::from_grey(&grey, width, height);
        picture.raw_width = width;
        picture.raw_height = height;
        picture.bgr = bgr;
        picture
    }

    /// Shrinks a picture of 256 greys to at most `MAX_WIDTH` across, each
    /// pixel the average of a square of the original, and keeps `SHADES`.
    pub fn from_grey(grey: &[u8], width: usize, height: usize) -> Picture {
        let by = width.div_ceil(MAX_WIDTH).max(1);
        let (w, h) = (width / by, height / by);
        let mut shades = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let sum: u32 = (0..by).flat_map(|dy| (0..by).map(move |dx| (dy, dx))).map(|(dy, dx)| grey[(y * by + dy) * width + x * by + dx] as u32).sum();
                shades.push((sum / (by * by) as u32 * SHADES / 256) as u8);
            }
        }
        Picture { width: w, height: h, shades, raw_width: 0, raw_height: 0, bgr: Vec::new() }
    }

    /// Drops the full-size BGR buffer once a picture only needs to be
    /// remembered for `difference`.
    pub fn light(&self) -> Picture {
        Picture { width: self.width, height: self.height, shades: self.shades.clone(), raw_width: 0, raw_height: 0, bgr: Vec::new() }
    }

    /// The share of pixels that are clearly not the same in the two pictures;
    /// 1 when the pictures are not of one size.
    pub fn difference(&self, other: &Picture) -> f64 {
        if (self.width, self.height) != (other.width, other.height) || self.shades.is_empty() {
            return 1.0;
        }
        let changed = self.shades.iter().zip(&other.shades).filter(|(a, b)| a.abs_diff(**b) >= 2).count();
        changed as f64 / self.shades.len() as f64
    }

    /// The picture as a PNG file of four bits a pixel.
    pub fn png(&self) -> Vec<u8> {
        let mut rows = Vec::with_capacity((self.width / 2 + 2) * self.height);
        for row in self.shades.chunks_exact(self.width) {
            // each row starts with its filter: none
            rows.push(0);
            rows.extend(row.chunks(2).map(|pair| pair[0] << 4 | pair.get(1).copied().unwrap_or(0)));
        }
        let mut header = Vec::new();
        header.extend((self.width as u32).to_be_bytes());
        header.extend((self.height as u32).to_be_bytes());
        // four bits deep, grey, and the only compression, filtering and interlacing there are
        header.extend([4, 0, 0, 0, 0]);
        let mut file = b"\x89PNG\r\n\x1a\n".to_vec();
        chunk(&mut file, b"IHDR", &header);
        chunk(&mut file, b"IDAT", &miniz_oxide::deflate::compress_to_vec_zlib(&rows, 9));
        chunk(&mut file, b"IEND", &[]);
        file
    }

    /// The full-size BGR picture as an 8-bit RGB PNG, or `png()` when only
    /// shades are present.
    pub fn color_png(&self) -> Vec<u8> {
        if self.bgr.len() != self.raw_width * self.raw_height * 3 || self.raw_width == 0 || self.raw_height == 0 {
            return self.png();
        }
        let mut rows = Vec::with_capacity((self.raw_width * 3 + 1) * self.raw_height);
        for row in self.bgr.chunks_exact(self.raw_width * 3) {
            rows.push(0);
            for p in row.chunks_exact(3) {
                rows.extend_from_slice(&[p[2], p[1], p[0]]);
            }
        }
        let mut header = Vec::new();
        header.extend((self.raw_width as u32).to_be_bytes());
        header.extend((self.raw_height as u32).to_be_bytes());
        header.extend([8, 2, 0, 0, 0]);
        let mut file = b"\x89PNG\r\n\x1a\n".to_vec();
        chunk(&mut file, b"IHDR", &header);
        chunk(&mut file, b"IDAT", &miniz_oxide::deflate::compress_to_vec_zlib(&rows, 6));
        chunk(&mut file, b"IEND", &[]);
        file
    }
}

/// Adds a chunk of a PNG file: `length, kind, data, checksum of kind and data`.
fn chunk(file: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    file.extend((data.len() as u32).to_be_bytes());
    let from = file.len();
    file.extend(kind);
    file.extend(data);
    let sum = crc32(&file[from..]);
    file.extend(sum.to_be_bytes());
}

fn crc32(data: &[u8]) -> u32 {
    let mut sum = !0u32;
    for byte in data {
        sum ^= *byte as u32;
        for _ in 0..8 {
            sum = sum >> 1 ^ if sum & 1 == 1 { 0xEDB8_8320 } else { 0 };
        }
    }
    !sum
}

pub fn base64(data: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for group in data.chunks(3) {
        let bits = (group[0] as u32) << 16 | (group.get(1).copied().unwrap_or(0) as u32) << 8 | group.get(2).copied().unwrap_or(0) as u32;
        for k in 0..4 {
            // a group of fewer than three bytes is filled up with `=`
            let digit = DIGITS[(bits >> (18 - 6 * k) & 63) as usize] as char;
            out.push(if k <= group.len() { digit } else { '=' });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn abstract_fallback_keeps_the_requested_display_and_screen() {
        for name in [":0", ":7.2", "unix/:7.2"] {
            let parsed = parse_display::parse_display(Some(name)).unwrap();
            let number = if name == ":0" { 0 } else { 7 };
            assert_eq!(abstract_path(&parsed), Some(format!("/tmp/.X11-unix/X{number}")));
            assert_eq!(parsed.screen, if name == ":0" { 0 } else { 2 });
        }
        for name in ["remote:0", "localhost:0", "tcp/localhost:0"] {
            let parsed = parse_display::parse_display(Some(name)).unwrap();
            assert_eq!(abstract_path(&parsed), None);
        }
    }

    #[test]
    fn base64_padding() {
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"M"), "TQ==");
    }

    #[test]
    fn crc_of_known_text() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b"IEND"), 0xAE42_6082);
    }

    #[test]
    fn shrinking() {
        // 2050 across is shrunk by three; white stays the lightest shade
        let picture = Picture::from_grey(&vec![255; 2050 * 6], 2050, 6);
        assert_eq!((picture.width, picture.height), (683, 2));
        assert!(picture.shades.iter().all(|s| *s == 15));
    }

    #[test]
    fn png_layout() {
        let picture = Picture { width: 3, height: 2, shades: vec![0, 15, 7, 1, 2, 3], raw_width: 0, raw_height: 0, bgr: Vec::new() };
        let file = picture.png();
        assert_eq!(&file[12..16], b"IHDR");
        assert_eq!(&file[16..24], &[0, 0, 0, 3, 0, 0, 0, 2]);
        let data = u32::from_be_bytes(file[33..37].try_into().unwrap()) as usize;
        let rows = miniz_oxide::inflate::decompress_to_vec_zlib(&file[41..41 + data]).unwrap();
        assert_eq!(rows, [0, 0x0F, 0x70, 0, 0x12, 0x30]);

        let colored = Picture::from_bgr(vec![10, 20, 30, 40, 50, 60], 2, 1);
        let rgb = colored.color_png();
        assert_eq!(&rgb[16..29], &[0, 0, 0, 2, 0, 0, 0, 1, 8, 2, 0, 0, 0]);
        let rgb_len = u32::from_be_bytes(rgb[33..37].try_into().unwrap()) as usize;
        let rgb_rows = miniz_oxide::inflate::decompress_to_vec_zlib(&rgb[41..41 + rgb_len]).unwrap();
        assert_eq!(rgb_rows, [0, 30, 20, 10, 60, 50, 40]);
        assert!(colored.light().bgr.is_empty());
    }

    #[test]
    fn one_window_for_each_process() {
        let window = |window, pid, area| Listed { window, pid, title: format!("w{window}"), area };
        let all = vec![window(1, 10, 100), window(2, 11, 50), window(3, 10, 400), window(4, 0, 900), window(5, 99, 900), window(6, 12, 5)];
        let kept: Vec<(u32, u32)> = by_process(all, 99).iter().map(|w| (w.window, w.pid)).collect();
        // process 10 keeps its larger window, in the place of its first; 0 and the launcher itself are gone
        assert_eq!(kept, [(3, 10), (2, 11), (6, 12)]);
    }

    #[test]
    fn differences() {
        let a = Picture { width: 2, height: 2, shades: vec![0, 0, 8, 8], raw_width: 0, raw_height: 0, bgr: Vec::new() };
        let b = Picture { width: 2, height: 2, shades: vec![1, 0, 8, 15], raw_width: 0, raw_height: 0, bgr: Vec::new() };
        assert_eq!(a.difference(&b), 0.25);
        assert_eq!(a.difference(&Picture { width: 4, height: 1, shades: vec![0; 4], raw_width: 0, raw_height: 0, bgr: Vec::new() }), 1.0);
    }

    #[test]
    fn switch_title_ids_in_window_titles() {
        assert_eq!(title_id("Ryujinx 1.1.1403 - Umineko (0100f6a00a684000) (v1.0.1)"), Some("0100F6A00A684000".to_string()));
        assert_eq!(title_id("Ryujinx"), None);
        assert_eq!(title_id("0200F6A00A684000"), None);
    }
}

//! What the machine needs for vntext to work, checked: each item says
//! whether it is there, in a sentence, and how to put it right.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::dict::store::Store;
use crate::screen::X11;
use crate::{ocr, translate, yomitan};

/// Maximum size of the rolling diagnostic log before it is trimmed.
const MAX_LOG_BYTES: usize = 64 * 1024;
const KEEP_LOG_BYTES: usize = 48 * 1024;

/// The setting of the kernel that lets a program read the memory of another.
const PTRACE: &str = "/proc/sys/kernel/yama/ptrace_scope";
/// What the permission asks of the system: to have it from now on and at once.
const ALLOW: &str = "echo 'kernel.yama.ptrace_scope = 0' > /etc/sysctl.d/90-vntext-ptrace.conf && sysctl -w kernel.yama.ptrace_scope=0";

pub struct Check {
    pub name: &'static str,
    pub ok: bool,
    /// what is the case, in a sentence
    pub said: String,
    /// how to put it right; nothing when it is right
    pub fix: String,
    /// a button can put it right
    pub allowable: bool,
}

/// What was found out about the machine; the checks only read this.
pub struct Env {
    /// `XDG_SESSION_TYPE`
    pub session: Option<String>,
    /// `XDG_CURRENT_DESKTOP`
    pub desktop: String,
    pub layer_shell: bool,
    pub x_server: bool,
    /// what `/proc/sys/kernel/yama/ptrace_scope` holds, if it is there
    pub ptrace: Option<String>,
    /// a game is running with Wine's Wayland driver, so its window is not an X11 one
    pub wayland_game: bool,
    /// the processes that have that driver loaded
    pub wayland_pids: Vec<u32>,
    /// on KDE, whether KWin lets this program take pictures of windows,
    /// which reading a Wayland window's text box takes
    pub pictures: Option<bool>,
    pub wl_copy: bool,
    pub dictionaries: bool,
    pub yomitan: bool,
    /// the services that have a key
    pub keys: Vec<&'static str>,
    pub pw_play: bool,
    /// a voice has been chosen in `tts.json`
    pub tts: bool,
}

impl Check {
    fn new(name: &'static str, ok: bool, said: &str, fix: &str) -> Check {
        Check { name, ok, said: said.to_string(), fix: if ok { String::new() } else { fix.to_string() }, allowable: false }
    }
}

pub fn checks(env: &Env) -> Vec<Check> {
    let wayland = env.session.as_deref() == Some("wayland");
    let gnome = env.desktop.split(':').any(|d| d.eq_ignore_ascii_case("gnome"));
    let strip = if env.layer_shell {
        Check::new("Dải nổi", true, "Desktop cho phép đặt dải nổi cạnh cửa sổ game.", "")
    } else if gnome {
        Check::new("Dải nổi", false, "GNOME không cho chương trình đặt cửa sổ nổi trên game (thiếu layer-shell), nên dải nổi không chạy được ở đó.", "Dùng KDE Plasma hoặc một desktop wlroots (Sway, Hyprland).")
    } else if !wayland {
        Check::new("Dải nổi", false, "Đây không phải phiên Wayland, mà dải nổi chỉ chạy trên Wayland có layer-shell.", "Đăng xuất rồi chọn phiên Wayland (ví dụ \"Plasma (Wayland)\") ở màn hình đăng nhập.")
    } else {
        Check::new("Dải nổi", false, "Desktop này không có layer-shell nên không đặt được dải nổi.", "Dùng KDE Plasma hoặc một desktop wlroots (Sway, Hyprland).")
    };
    let x = Check::new("Cửa sổ X11 (XWayland)", env.x_server, if env.x_server { "Tới được máy chủ X, nơi cửa sổ game Wine/Proton nằm." } else { "Không tới được máy chủ X, nên tool không tìm được cửa sổ game X11." }, "Kiểm tra DISPLAY/XAUTHORITY và XWayland của phiên desktop. Nếu XWayland chưa cài: xorg-xwayland trên Arch, xwayland trên Debian/Ubuntu. Nếu socket của phiên bị mất, lưu công việc rồi đăng xuất/đăng nhập lại; không cần đóng tool để xem chẩn đoán.");
    let memory = match env.ptrace.as_deref().map(str::trim) {
        None | Some("0") => Check::new("Đọc bộ nhớ game", true, "Tool đọc được bộ nhớ của tiến trình khác cùng người dùng.", ""),
        Some(value) => {
            let mut memory = Check::new(
                "Đọc bộ nhớ game",
                false,
                &format!("Hệ thống đang cấm đọc bộ nhớ của tiến trình khác (kernel.yama.ptrace_scope = {value}), nên tool không lấy được text của game."),
                "Bấm \"Cho phép\" (hỏi mật khẩu), hoặc chạy: sudo sysctl kernel.yama.ptrace_scope=0 (giữ luôn sau khi khởi động lại: ghi dòng kernel.yama.ptrace_scope = 0 vào /etc/sysctl.d/90-vntext-ptrace.conf).",
            );
            memory.allowable = true;
            memory
        }
    };
    let kde = env.desktop.split(':').any(|d| d.eq_ignore_ascii_case("kde"));
    let window = if env.wayland_game && !kde {
        Check::new("Cửa sổ game Wayland", false, "Có game Wine đang chạy bằng Wayland driver, mà tool chỉ hỏi được cửa sổ Wayland qua KWin, nên ngoài KDE chưa hỗ trợ.", "Tắt Wayland driver của Wine cho game đó (Faugus: bỏ tuỳ chọn Wayland) để nó chạy qua XWayland.")
    } else if env.wayland_game {
        Check::new("Cửa sổ game Wayland", true, "Có game Wine chạy bằng Wayland driver; tool hỏi KWin về cửa sổ của nó.", "")
    } else {
        Check::new("Cửa sổ game Wayland", true, "Không thấy game nào chạy bằng Wayland driver của Wine.", "")
    };
    let copy = Check::new("Nút chép (wl-copy)", env.wl_copy, if env.wl_copy { "Có wl-copy để chép câu vào clipboard." } else { "Không có wl-copy nên nút chép và chép chữ đã chọn không chạy." }, "Cài gói wl-clipboard (Arch: sudo pacman -S wl-clipboard; Debian/Ubuntu: sudo apt install wl-clipboard).");
    let said = match (env.dictionaries, env.yomitan) {
        (true, true) => "Có từ điển đã nhập, và Yomitan cũng trả lời.",
        (true, false) => "Có từ điển đã nhập để tra từ.",
        (false, true) => "Chưa nhập từ điển nào, nhưng Yomitan của trình duyệt đang trả lời.",
        (false, false) => "Chưa có từ điển nào để tra từ: chưa nhập từ điển và Yomitan không trả lời.",
    };
    let lookup = Check::new("Tra từ", env.dictionaries || env.yomitan, said, "Mở hộp cài đặt (bánh răng trên dải nổi), tab \"Từ điển\": tải một từ điển của Yomitan rồi thêm vào. Hoặc bật Yomitan API trong Firefox (xem README).");
    let said = if env.keys.is_empty() { "Chưa có key nào; tool dịch bằng Google Dịch, không cần key.".to_string() } else { format!("Có key của: {}.", env.keys.join(", ")) };
    let translating = Check::new("Dịch", true, &said, "");
    let mut all = vec![strip, x, memory, window];
    // only a game with a Wayland window is read through KWin's pictures
    match env.pictures {
        Some(true) => all.push(Check::new("Chụp cửa sổ qua KWin", true, "KWin cho vntext chụp cửa sổ, nên OCR đọc được cả cửa sổ Wayland.", "")),
        Some(false) => all.push(Check::new(
            "Chụp cửa sổ qua KWin",
            !env.wayland_game,
            "KWin chưa cho vntext chụp cửa sổ. Việc này chỉ cần cho OCR trên game chạy bằng Wayland driver của Wine.",
            "Bấm \"Thêm vào menu ứng dụng\" trong cửa sổ chọn game (hoặc chạy: vntext install), rồi mở lại vntext.",
        )),
        None => {}
    }
    all.extend([copy, lookup, translating]);
    let speech = if env.pw_play {
        Check::new("Giọng đọc (pw-play)", true, "Có pw-play để phát giọng đọc A.I.VOICE2 qua PipeWire.", "")
    } else {
        Check::new(
            "Giọng đọc (pw-play)",
            !env.tts,
            if env.tts {
                "Đã chọn giọng đọc A.I.VOICE2 nhưng thiếu pw-play nên không phát được tiếng."
            } else {
                "Chưa có pw-play (chỉ cần nếu dùng giọng đọc A.I.VOICE2)."
            },
            "Cài gói pipewire-audio (Arch: sudo pacman -S pipewire-audio) hoặc pipewire-bin (Debian/Ubuntu: sudo apt install pipewire-bin).",
        )
    };
    all.push(speech);
    all
}

fn tts_configured(saved: &serde_json::Value) -> bool {
    saved["games"].as_object().is_some_and(|games| games.values().any(|g| g["voice"].as_str().is_some_and(|v| !v.trim().is_empty())))
}

/// Finds out about this machine. `layer_shell` is the toolkit's answer, which
/// only the program that has started it can give.
pub fn gather(layer_shell: bool) -> Env {
    let keys = translate::SERVICES.iter().filter(|k| k.service.keyed() && !translate::setup(k.service).key.is_empty()).map(|k| k.label).collect();
    let wayland = wine_on_wayland();
    let tts_file = crate::ocr::config_dir("XDG_CONFIG_HOME", ".config").join("tts.json");
    let tts = std::fs::read(tts_file).ok().and_then(|b| serde_json::from_slice(&b).ok()).is_some_and(|v| tts_configured(&v));
    Env {
        session: std::env::var("XDG_SESSION_TYPE").ok(),
        desktop: std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default(),
        layer_shell,
        x_server: X11::open().is_ok(),
        ptrace: std::fs::read_to_string(PTRACE).ok(),
        wayland_game: !wayland.is_empty(),
        wayland_pids: wayland,
        pictures: std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.split(':').any(|d| d.eq_ignore_ascii_case("kde"))).then(|| crate::kwin::allowed().is_ok()),
        wl_copy: on_path("wl-copy"),
        dictionaries: Store::open().is_ok_and(|store| store.ready()),
        yomitan: yomitan::lookup("あ").is_ok(),
        keys,
        pw_play: on_path("pw-play"),
        tts,
    }
}

/// The processes of this user that have Wine's Wayland driver loaded,
/// which is what makes a game's window a Wayland one.
fn wine_on_wayland() -> Vec<u32> {
    let Ok(procs) = std::fs::read_dir("/proc") else { return Vec::new() };
    let pids = procs.flatten().filter_map(|e| e.file_name().to_string_lossy().parse::<u32>().ok());
    pids.filter(|pid| std::fs::read_to_string(format!("/proc/{pid}/maps")).is_ok_and(|maps| maps.contains("winewayland.drv"))).collect()
}

/// Whether a program of that name is in one of the directories of `PATH`.
pub fn on_path(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(program).is_file()))
}

/// Allows reading the memory of other programs, now and from the next boot
/// on. The system asks the reader for the password.
pub fn allow_ptrace() -> Result<(), String> {
    let by_hand = "Chạy tay: sudo sysctl kernel.yama.ptrace_scope=0";
    let done = Command::new("pkexec").args(["sh", "-c", ALLOW]).status();
    match done {
        Ok(status) if status.success() => Ok(()),
        // what pkexec says when the window for the password is closed, and when the password is wrong
        Ok(status) if matches!(status.code(), Some(126 | 127)) => Err("Chưa được cấp quyền (đã huỷ hoặc nhập sai mật khẩu).".to_string()),
        Ok(status) => Err(format!("Không đặt được ({status}). {by_hand}")),
        Err(e) => Err(format!("Không chạy được pkexec: {e}. {by_hand}")),
    }
}

/// What `vntext doctor` prints, and whether everything is in order.
pub fn report(env: &Env) -> (String, bool) {
    let checks = checks(env);
    let mut out = String::new();
    for check in &checks {
        out.push_str(&format!("[{}] {}: {}\n", if check.ok { "đạt" } else { "KHÔNG ĐẠT" }, check.name, check.said));
        if !check.fix.is_empty() {
            out.push_str(&format!("      Cách sửa: {}\n", check.fix));
        }
    }
    (out, checks.iter().all(|c| c.ok))
}

pub fn run() {
    // the toolkit can only say whether there is a layer shell once it has started
    let layer_shell = gtk4::init().is_ok() && gtk4_layer_shell::is_supported();
    let (text, ok) = report(&gather(layer_shell));
    print!("{text}");
    std::process::exit(if ok { 0 } else { 1 });
}

/// Rolling diagnostic log path (`$XDG_STATE_HOME/vntext/vntext.log`).
pub fn log_path() -> PathBuf {
    ocr::config_dir("XDG_STATE_HOME", ".local/state").join("vntext.log")
}

/// Strips ANSI escapes and redacts common API-key patterns before writing a log line.
pub fn sanitize_log_line(raw: &str) -> String {
    let mut clean = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            for c in chars.by_ref().skip(1) {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
        } else if c != '\r' && c != '\n' {
            clean.push(c);
        }
    }
    redact_secrets(clean.trim())
}

fn redact_secrets(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let rest = &text[i..];
        let prefix = if rest.starts_with("key=") {
            Some(4)
        } else if rest.starts_with("AIza") || rest.starts_with("sk-") {
            Some(0)
        } else {
            None
        };
        if let Some(keep) = prefix {
            out.push_str(&rest[..keep]);
            out.push_str("[REDACTED]");
            i += keep;
            while i < bytes.len() && !matches!(bytes[i], b' ' | b'\t' | b'&' | b'"' | b'\'' | b',' | b')' | b']') {
                i += 1;
            }
        } else {
            let ch = rest.chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn timestamp() -> String {
    let mut now = 0 as libc::time_t;
    let mut tm = std::mem::MaybeUninit::<libc::tm>::zeroed();
    unsafe {
        libc::time(&mut now);
        if libc::localtime_r(&now, tm.as_mut_ptr()).is_null() {
            return now.to_string();
        }
        let tm = tm.assume_init();
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min,
            tm.tm_sec,
        )
    }
}

fn append_log(path: &Path, line: &str) {
    let cleaned = sanitize_log_line(line);
    if cleaned.is_empty() {
        return;
    }
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(meta) = fs::metadata(path) {
        if meta.len() as usize > MAX_LOG_BYTES {
            if let Ok(bytes) = fs::read(path) {
                let start = bytes.len().saturating_sub(KEEP_LOG_BYTES);
                let cut = bytes[start..].iter().position(|&b| b == b'\n').map_or(start, |p| start + p + 1);
                let _ = ocr::write_atomic(path, &bytes[cut..], true);
            }
        }
    }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "[{}] {cleaned}", timestamp());
    }
}

fn read_tail(path: &Path, max_lines: usize) -> String {
    let Ok(content) = fs::read_to_string(path) else {
        return String::new();
    };
    let lines: Vec<&str> = content.lines().collect();
    let start = lines.len().saturating_sub(max_lines);
    lines[start..].join("\n")
}

/// Appends one sanitized operational event line to the rolling diagnostic log.
pub fn log(line: &str) {
    append_log(&log_path(), line);
}

/// Reads the last `max_lines` entries of the rolling diagnostic log.
pub fn tail_log(max_lines: usize) -> String {
    read_tail(&log_path(), max_lines)
}

/// Copies `text` to the Wayland clipboard via `wl-copy`.
pub fn copy_to_clipboard(text: &str) -> Result<(), String> {
    let mut child = Command::new("wl-copy")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Không chạy được wl-copy: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(text.as_bytes()).map_err(|e| format!("Không ghi được clipboard: {e}"))?;
    }
    let output = child.wait_with_output().map_err(|e| format!("Lỗi wl-copy: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(if err.is_empty() { format!("wl-copy thoát mã {}", output.status) } else { err })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fine() -> Env {
        Env { session: Some("wayland".to_string()), desktop: "KDE".to_string(), layer_shell: true, x_server: true, ptrace: Some("0\n".to_string()), wayland_game: false, wayland_pids: Vec::new(), pictures: None, wl_copy: true, dictionaries: true, yomitan: false, keys: Vec::new(), pw_play: true, tts: false }
    }

    fn failing(env: &Env) -> Vec<&'static str> {
        checks(env).into_iter().filter(|c| !c.ok).map(|c| c.name).collect()
    }

    #[test]
    fn a_machine_that_has_everything() {
        let (text, ok) = report(&fine());
        assert!(ok, "{text}");
        assert!(!text.contains("Cách sửa"));
    }

    #[test]
    fn gnome_cannot_have_the_strip() {
        let env = Env { desktop: "ubuntu:GNOME".to_string(), layer_shell: false, ..fine() };
        let strip = &checks(&env)[0];
        assert!(!strip.ok && strip.said.contains("GNOME") && strip.fix.contains("KDE"));
        // another desktop without it, and a session that is not Wayland, are told apart
        let other = Env { desktop: "XFCE".to_string(), session: Some("x11".to_string()), layer_shell: false, ..fine() };
        assert!(checks(&other)[0].fix.contains("Wayland"));
        let wayland = Env { desktop: "weston".to_string(), layer_shell: false, ..fine() };
        assert!(checks(&wayland)[0].said.contains("layer-shell"));
    }

    #[test]
    fn memory_is_readable_only_at_zero() {
        for (value, ok) in [(Some("0\n"), true), (None, true), (Some("1\n"), false), (Some("2"), false), (Some("3"), false)] {
            let env = Env { ptrace: value.map(str::to_string), ..fine() };
            let memory = &checks(&env)[2];
            assert_eq!((memory.ok, memory.allowable), (ok, !ok), "{value:?}");
        }
        let denied = Env { ptrace: Some("1".to_string()), ..fine() };
        assert!(checks(&denied)[2].said.contains("ptrace_scope = 1"));
        assert!(checks(&denied)[2].fix.contains("Cho phép"));
    }

    #[test]
    fn what_is_missing_is_said() {
        let env = Env { x_server: false, wl_copy: false, dictionaries: false, ..fine() };
        assert_eq!(failing(&env), ["Cửa sổ X11 (XWayland)", "Nút chép (wl-copy)", "Tra từ"]);
        // Yomitan alone is enough to look words up
        assert_eq!(failing(&Env { dictionaries: false, yomitan: true, ..fine() }), Vec::<&str>::new());
        let (text, ok) = report(&env);
        assert!(!ok && text.contains("[KHÔNG ĐẠT] Nút chép (wl-copy)") && text.contains("wl-clipboard"));
    }

    #[test]
    fn wayland_games_need_kwin() {
        let on_kde = Env { wayland_game: true, ..fine() };
        assert!(checks(&on_kde)[3].ok && checks(&on_kde)[3].said.contains("KWin"));
        let elsewhere = Env { wayland_game: true, desktop: "sway".to_string(), ..fine() };
        let window = &checks(&elsewhere)[3];
        assert!(!window.ok && window.fix.contains("Wayland driver"));
        assert_eq!(failing(&elsewhere), ["Cửa sổ game Wayland"]);
        assert!(checks(&fine())[3].ok);
    }

    #[test]
    fn pictures_matter_for_wayland_games_only() {
        let refused = Env { pictures: Some(false), ..fine() };
        assert!(failing(&refused).is_empty());
        let needed = Env { pictures: Some(false), wayland_game: true, ..fine() };
        assert_eq!(failing(&needed), ["Chụp cửa sổ qua KWin"]);
        assert!(failing(&Env { pictures: Some(true), wayland_game: true, ..fine() }).is_empty());
    }

    #[test]
    fn translating_never_fails_for_want_of_a_key() {
        assert!(checks(&fine())[6].said.contains("Google"));
        let keyed = Env { keys: vec!["Gemini", "Claude"], ..fine() };
        assert!(checks(&keyed)[6].ok && checks(&keyed)[6].said.contains("Gemini, Claude"));
    }

    #[test]
    fn programs_on_the_path() {
        assert!(on_path("sh"));
        assert!(!on_path("no-such-program-vntext"));
    }

    #[test]
    fn pw_play_matters_only_when_tts_is_configured() {
        assert!(failing(&Env { pw_play: false, tts: false, ..fine() }).is_empty());
        assert_eq!(failing(&Env { pw_play: false, tts: true, ..fine() }), ["Giọng đọc (pw-play)"]);
        assert!(failing(&Env { pw_play: true, tts: true, ..fine() }).is_empty());
        assert!(tts_configured(&serde_json::json!({"games": {"game.exe": {"voice": "v"}}})));
        assert!(!tts_configured(&serde_json::json!({"games": {"game.exe": {"voice": ""}}})));
    }

    #[test]
    fn diagnostic_log_sanitizes_and_tails() {
        assert_eq!(
            sanitize_log_line("\x1b[33merror url=https://x?key=secret123&a=1 tok=AIzaSyAbc123 sk-live999\x1b[0m"),
            "error url=https://x?key=[REDACTED]&a=1 tok=[REDACTED] [REDACTED]"
        );
        let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("vntext-log-test-{}-{unique}.log", std::process::id()));
        append_log(&path, "first event");
        append_log(&path, "second event");
        append_log(&path, "third event");
        let tail = read_tail(&path, 2);
        let _ = fs::remove_file(&path);
        assert!(!tail.contains("first event"));
        assert!(tail.contains("second event") && tail.contains("third event"));
    }
}

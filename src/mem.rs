//! Reading another process's memory from the outside (/proc/<pid>/{maps,pagemap,mem}).

use std::collections::HashMap;
use std::fs::{self, File};
use std::io;
use std::os::unix::fs::FileExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::fs::OpenOptionsExt;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};

const PAGE: u64 = 4096;
const CHUNK: usize = 8 << 20;
/// Strings starting in the last OVERLAP bytes of a chunk are left to the next chunk.
const OVERLAP: usize = 16 << 10;

const SKIP: &[&str] = &[
    "[vvar",
    "[vdso",
    "[vsyscall",
    "memfd:doublemapper",
    "memfd:pulseaudio",
    "frida-agent",
];

pub struct Mapping {
    pub start: u64,
    pub end: u64,
    pub perms: String,
    pub offset: u64,
    pub dev: String,
    pub inode: u64,
    pub path: String,
}

impl Mapping {
    fn shared(&self) -> bool {
        self.perms.as_bytes()[3] == b's'
    }

    fn wanted(&self, all: bool) -> bool {
        let p = self.perms.as_bytes();
        if p[0] != b'r' || (!all && p[1] != b'w') {
            return false;
        }
        let path = self.path.as_str();
        if SKIP.iter().any(|s| path.contains(s)) {
            return false;
        }
        // Device mappings (GPU etc.) must never be read.
        if path.starts_with("/dev/") && !path.starts_with("/dev/shm/") && !path.starts_with("/dev/zero") {
            return false;
        }
        if self.shared() {
            return ["/dev/shm/", "/dev/zero", "/memfd:", "/SYSV"].iter().any(|s| path.starts_with(s));
        }
        true
    }
}

pub fn read_maps(pid: u32) -> io::Result<Vec<Mapping>> {
    let text = fs::read_to_string(format!("/proc/{pid}/maps"))?;
    let mut maps = Vec::new();
    for line in text.lines() {
        let mut it = line.splitn(6, ' ');
        let (Some(range), Some(perms), Some(offset), Some(dev), Some(inode)) =
            (it.next(), it.next(), it.next(), it.next(), it.next())
        else {
            continue;
        };
        let Some((start, end)) = range.split_once('-') else { continue };
        let (Ok(start), Ok(end)) = (u64::from_str_radix(start, 16), u64::from_str_radix(end, 16)) else {
            continue;
        };
        if perms.len() < 4 {
            continue;
        }
        maps.push(Mapping {
            start,
            end,
            perms: perms.to_string(),
            offset: u64::from_str_radix(offset, 16).unwrap_or(0),
            dev: dev.to_string(),
            inode: inode.parse().unwrap_or(0),
            path: it.next().unwrap_or("").trim().to_string(),
        });
    }
    Ok(maps)
}

#[derive(Default)]
pub struct Stats {
    pub bytes: u64,
    pub maps: usize,
}

/// The name of a process: the first 15 bytes of its file name, which may
/// end in the middle of a character.
pub fn name(pid: u32) -> String {
    let name = std::fs::read(format!("/proc/{pid}/comm")).unwrap_or_default();
    String::from_utf8_lossy(&name).trim().replace('\t', " ")
}

pub struct Proc {
    pub pid: u32,
    mem: File,
    pagemap: File,
}

impl Proc {
    pub fn open(pid: u32) -> io::Result<Proc> {
        Ok(Proc {
            pid,
            mem: File::open(format!("/proc/{pid}/mem"))?,
            pagemap: File::open(format!("/proc/{pid}/pagemap"))?,
        })
    }

    /// Directories the game's files are likely to be in, best guess first:
    /// where the executables mapped into the process live, then the working
    /// directory. The executable comes first because it does not depend on
    /// how the game was launched; under Wine it shows up with its real path.
    pub fn game_dirs(&self) -> Vec<PathBuf> {
        let mut dirs: Vec<PathBuf> = Vec::new();
        let exes = read_maps(self.pid).unwrap_or_default().into_iter().filter(|m| m.path.to_lowercase().ends_with(".exe"));
        let cwd = fs::read_link(format!("/proc/{}/cwd", self.pid)).ok();
        for dir in exes.filter_map(|m| Path::new(&m.path).parent().map(Path::to_path_buf)).chain(cwd) {
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
        dirs
    }

    /// The first file in the game's directories whose name (lowercased, as
    /// Windows games are careless about case) satisfies `wanted`.
    pub fn game_file(&self, wanted: impl Fn(&str) -> bool) -> Option<PathBuf> {
        self.game_files(wanted).into_iter().next()
    }

    /// Every such file in the first of the game's directories that has any,
    /// sorted by name.
    pub fn game_files(&self, wanted: impl Fn(&str) -> bool) -> Vec<PathBuf> {
        for dir in self.game_dirs() {
            let Ok(entries) = fs::read_dir(&dir) else { continue };
            let mut found: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|path| path.file_name().is_some_and(|n| wanted(&n.to_string_lossy().to_lowercase())))
                .collect();
            if !found.is_empty() {
                found.sort();
                return found;
            }
        }
        Vec::new()
    }

    /// Reads as much of `buf` as possible at `addr`; returns the number of bytes read.
    pub fn read(&self, addr: u64, buf: &mut [u8]) -> usize {
        let mut done = 0;
        while done < buf.len() {
            match self.mem.read_at(&mut buf[done..], addr + done as u64) {
                Ok(0) | Err(_) => break,
                Ok(n) => done += n,
            }
        }
        done
    }

    /// Walks every resident page once and hands it to `f(base, data, limit, mapping)`.
    /// Only strings starting before `limit` should be reported from a chunk.
    pub fn scan(&self, all: bool, f: impl FnMut(u64, &[u8], usize, &Mapping)) -> io::Result<Stats> {
        self.scan_where(all, |_| true, f)
    }

    /// Like `scan`, reading only the mappings that `keep` accepts.
    pub fn scan_where(
        &self,
        all: bool,
        keep: impl Fn(&Mapping) -> bool,
        mut f: impl FnMut(u64, &[u8], usize, &Mapping),
    ) -> io::Result<Stats> {
        let mut buf = vec![0u8; CHUNK];
        let mut stats = Stats::default();
        let maps = self.runs(all, keep, |run, m| self.read_run(run, &mut buf, m, &mut f, &mut stats))?;
        Ok(Stats { maps, ..stats })
    }

    /// A shared file may still hold game data after Linux clears every alias's
    /// PTEs. Read only allocated extents through one complete writable mapping;
    /// reading holes in an emulator's sparse RAM would allocate them.
    pub fn scan_shared(
        &self,
        keep: impl Fn(&Mapping) -> bool,
        mut f: impl FnMut(u64, &[u8], usize, &Mapping),
    ) -> io::Result<Stats> {
        let maps = read_maps(self.pid)?;
        let mut seen = std::collections::HashSet::new();
        let mut stats = Stats::default();
        let mut buf = vec![0u8; CHUNK];
        for entry in fs::read_dir(format!("/proc/{}/fd", self.pid))?.flatten() {
            let Ok(target) = fs::read_link(entry.path()) else { continue };
            if !target.to_string_lossy().starts_with("/dev/shm/") {
                continue;
            }
            // An fd may be closed and reused as a pipe between readlink and open.
            let Ok(file) = fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY).open(entry.path()) else { continue };
            let Ok(meta) = file.metadata() else { continue };
            if !meta.is_file() || meta.len() == 0 {
                continue;
            }
            let dev = format!("{:02x}:{:02x}", libc::major(meta.dev()), libc::minor(meta.dev()));
            if seen.contains(&(meta.dev(), meta.ino())) {
                continue;
            }
            let Some(map) = maps.iter().find(|m| {
                m.shared() && m.wanted(false) && m.path.starts_with("/dev/shm/")
                    && m.dev == dev && m.inode == meta.ino() && m.offset == 0
                    && m.end - m.start >= meta.len() && keep(m)
            }) else { continue };
            seen.insert((meta.dev(), meta.ino()));
            stats.maps += 1;
            let mut offset = 0;
            while offset < meta.len() {
                let start = unsafe { libc::lseek(file.as_raw_fd(), offset as i64, libc::SEEK_DATA) };
                if start < 0 || start as u64 >= meta.len() { break }
                let end = unsafe { libc::lseek(file.as_raw_fd(), start, libc::SEEK_HOLE) };
                if end <= start { break }
                let end = (end as u64).min(meta.len());
                self.read_run((map.start + start as u64, map.start + end), &mut buf, map, &mut f, &mut stats);
                offset = end;
            }
        }
        Ok(stats)
    }

    /// Hands the first `len` bytes of every resident page to `f(page address, bytes)`.
    /// Far quicker than `scan` when what is searched for sits at a fixed place in a page.
    pub fn page_heads(&self, keep: impl Fn(&Mapping) -> bool, len: usize, mut f: impl FnMut(u64, &[u8])) -> io::Result<()> {
        let mut head = vec![0u8; len];
        self.runs(false, keep, |(start, end), _| {
            for page in (start..end).step_by(PAGE as usize) {
                if self.read(page, &mut head) == len {
                    f(page, &head);
                }
            }
        })?;
        Ok(())
    }

    /// Finds the runs of resident pages, each page once, and returns the
    /// number of mappings looked at.
    ///
    /// Emulators map the same shared memory file many times, so pages of shared
    /// mappings are deduplicated by (file, page offset). Non-resident pages are
    /// never touched: reading a hole in a shm mapping would allocate it.
    fn runs(&self, all: bool, keep: impl Fn(&Mapping) -> bool, mut f: impl FnMut((u64, u64), &Mapping)) -> io::Result<usize> {
        let maps = read_maps(self.pid)?;
        let mut seen: HashMap<(String, u64), Vec<u64>> = HashMap::new();
        let mut pm = vec![0u8; 8 * 65536];
        let mut visited = 0;

        for m in maps.iter().filter(|m| m.wanted(all) && keep(m)) {
            let mut bits = if m.shared() && m.inode != 0 {
                Some(seen.entry((m.dev.clone(), m.inode)).or_default())
            } else {
                None
            };
            let npages = (m.end - m.start) / PAGE;
            let fpage0 = m.offset / PAGE;
            if let Some(b) = &bits {
                if all_set(b, fpage0, npages) {
                    continue;
                }
            }
            visited += 1;

            let mut run: Option<(u64, u64)> = None;
            let mut pg = 0u64;
            while pg < npages {
                let want = (npages - pg).min(65536) as usize;
                let got = match self.pagemap.read_at(&mut pm[..want * 8], (m.start / PAGE + pg) * 8) {
                    Ok(n) => n / 8,
                    Err(_) => 0,
                };
                if got == 0 {
                    break;
                }
                for i in 0..got {
                    let entry = u64::from_le_bytes(pm[i * 8..i * 8 + 8].try_into().unwrap());
                    // bit 63: present, bit 62: swapped
                    let mut resident = entry >> 62 != 0;
                    if resident {
                        if let Some(b) = bits.as_mut() {
                            resident = !test_and_set(b, fpage0 + pg + i as u64);
                        }
                    }
                    let addr = m.start + (pg + i as u64) * PAGE;
                    match (&mut run, resident) {
                        (Some(r), true) => r.1 = addr + PAGE,
                        (None, true) => run = Some((addr, addr + PAGE)),
                        (Some(_), false) => f(run.take().unwrap(), m),
                        (None, false) => {}
                    }
                }
                pg += got as u64;
            }
            if let Some(r) = run.take() {
                f(r, m);
            }
        }
        Ok(visited)
    }

    fn read_run(
        &self,
        (mut pos, end): (u64, u64),
        buf: &mut [u8],
        m: &Mapping,
        f: &mut impl FnMut(u64, &[u8], usize, &Mapping),
        stats: &mut Stats,
    ) {
        while pos < end {
            let len = ((end - pos) as usize).min(CHUNK);
            let n = self.read(pos, &mut buf[..len]);
            if n == 0 {
                break;
            }
            let last = n < len || pos + len as u64 >= end;
            f(pos, &buf[..n], if last { n } else { n - OVERLAP }, m);
            stats.bytes += n as u64;
            if last {
                break;
            }
            pos += (len - OVERLAP) as u64;
        }
    }
}

fn all_set(bits: &[u64], start: u64, count: u64) -> bool {
    (start..start + count).all(|p| bits.get((p / 64) as usize).is_some_and(|w| w >> (p % 64) & 1 == 1))
}

fn test_and_set(bits: &mut Vec<u64>, page: u64) -> bool {
    let word = (page / 64) as usize;
    if word >= bits.len() {
        bits.resize(word + 1, 0);
    }
    let mask = 1u64 << (page % 64);
    let was = bits[word] & mask != 0;
    bits[word] |= mask;
    was
}

/// The kernel keeps only this many bytes of a process name.
const COMM_LEN: usize = 15;
/// How long to wait for a process with the right name before taking one
/// that only mentions it in its command line.
const WAIT_FOR_GAME: std::time::Duration = std::time::Duration::from_secs(20);

/// Resolves a pid or a (case-insensitive) substring of a process name / command line.
///
/// A process whose own name matches beats one that merely has the text in
/// its command line: a game started through a launcher has wrapper processes
/// (umu-run, proton) that carry the game's path as an argument, run in the
/// game's directory and can be as large as the game itself. Among equals the
/// one with the largest RSS wins.
pub fn resolve(target: &str) -> Result<u32, String> {
    if let Ok(pid) = target.parse::<u32>() {
        return Ok(pid);
    }
    // A launcher's wrappers exist before the game does. Give the game a
    // while to appear rather than settling for a wrapper.
    let mut waited = false;
    let started = std::time::Instant::now();
    let (pid, cmdline) = loop {
        match find(target)? {
            Some((true, pid, cmdline)) => break (pid, cmdline),
            found if started.elapsed() >= WAIT_FOR_GAME => match found {
                Some((_, pid, cmdline)) => break (pid, cmdline),
                None => return Err(format!("no process matching '{target}'")),
            },
            _ => {
                if !waited {
                    eprintln!("waiting for a process named '{target}'...");
                    waited = true;
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
        }
    };
    eprintln!("target: pid {pid} ({cmdline})");
    Ok(pid)
}

/// The best match for `target`: whether it matches by name, its pid and command line.
fn find(target: &str) -> Result<Option<(bool, u32, String)>, String> {
    let needle = target.to_lowercase();
    // the limit is in bytes and may cut a character in two, so bytes are compared
    let name = &needle.as_bytes()[..needle.len().min(COMM_LEN)];
    let me = std::process::id();
    let mut best: Option<((bool, u64), u32, String)> = None;
    for entry in fs::read_dir("/proc").map_err(|e| e.to_string())?.flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else { continue };
        if pid == me {
            continue;
        }
        let comm = fs::read(format!("/proc/{pid}/comm")).unwrap_or_default().to_ascii_lowercase();
        let cmdline = fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
        let cmdline = String::from_utf8_lossy(&cmdline).replace('\0', " ");
        let named = memchr::memmem::find(&comm, name).is_some();
        if !named && !cmdline.to_lowercase().contains(&needle) {
            continue;
        }
        let rss = fs::read_to_string(format!("/proc/{pid}/statm"))
            .ok()
            .and_then(|s| s.split(' ').nth(1).and_then(|v| v.parse::<u64>().ok()))
            .unwrap_or(0);
        if best.as_ref().is_none_or(|b| (named, rss) > b.0) {
            best = Some(((named, rss), pid, cmdline.trim().to_string()));
        }
    }
    Ok(best.map(|((named, _), pid, cmdline)| (named, pid, cmdline)))
}

/// Why opening `/proc/<pid>/mem` returned `PermissionDenied`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum AccessDenied {
    /// `kernel.yama.ptrace_scope` is non-zero (system-wide restriction).
    PtraceScope(String),
    /// Same UID and `ptrace_scope == 0`, yet `/proc/<pid>/mem` is owned by root:
    /// the target process cleared `PR_SET_DUMPABLE` (e.g. Ryujinx 1.4+) or runs setcap/sandboxed.
    NonDumpable,
    /// The target process belongs to another user.
    DifferentUser { target: u32, mine: u32 },
    /// Another kernel, LSM, or sandbox denial.
    Other,
}

fn parse_status_uid(status: &str) -> Option<u32> {
    status
        .lines()
        .find(|line| line.starts_with("Uid:"))
        .and_then(|line| {
            let mut fields = line.split_whitespace().skip(1);
            let real = fields.next()?.parse::<u32>().ok()?;
            Some(fields.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(real))
        })
}

fn classify_denied(ptrace_scope: Option<&str>, target_uid: Option<u32>, mem_owner: Option<u32>, my_uid: u32) -> AccessDenied {
    if let Some(value) = ptrace_scope.map(str::trim).filter(|v| !v.is_empty() && *v != "0") {
        return AccessDenied::PtraceScope(value.to_string());
    }
    if let Some(target) = target_uid.filter(|&uid| uid != my_uid) {
        return AccessDenied::DifferentUser { target, mine: my_uid };
    }
    if my_uid != 0 && mem_owner == Some(0) {
        return AccessDenied::NonDumpable;
    }
    AccessDenied::Other
}

/// Inspects kernel/proc metadata to explain why reading `pid`'s memory was refused.
pub fn diagnose_denied(pid: u32) -> AccessDenied {
    let ptrace = fs::read_to_string("/proc/sys/kernel/yama/ptrace_scope").ok();
    let status = fs::read_to_string(format!("/proc/{pid}/status")).ok();
    let target_uid = status.as_deref().and_then(parse_status_uid);
    let mem_owner = fs::metadata(format!("/proc/{pid}/mem")).ok().map(|m| m.uid());
    let my_uid = unsafe { libc::geteuid() };
    classify_denied(ptrace.as_deref(), target_uid, mem_owner, my_uid)
}

/// Compact one-line `/proc` permission snapshot for diagnostics reports.
pub fn proc_debug_info(pid: u32) -> String {
    let ptrace = fs::read_to_string("/proc/sys/kernel/yama/ptrace_scope")
        .ok()
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| "none".to_string());
    let target_uid = fs::read_to_string(format!("/proc/{pid}/status"))
        .ok()
        .and_then(|s| parse_status_uid(&s))
        .map(|u| u.to_string())
        .unwrap_or_else(|| "?".to_string());
    let mem_owner = fs::metadata(format!("/proc/{pid}/mem"))
        .ok()
        .map(|m| m.uid().to_string())
        .unwrap_or_else(|| "?".to_string());
    let my_uid = unsafe { libc::geteuid() };
    format!("uid={target_uid} me={my_uid} mem_owner={mem_owner} ptrace_scope={ptrace}")
}

/// Actionable CLI hint when `Proc::open(pid)` fails with `PermissionDenied`.
pub fn denied_cli_hint(pid: u32, reason: &AccessDenied) -> String {
    match reason {
        AccessDenied::PtraceScope(value) => {
            format!("\nkernel.yama.ptrace_scope = {value} blocks reading another process's memory; run `vntext doctor` for how to allow it")
        }
        AccessDenied::NonDumpable => {
            if name(pid).to_ascii_lowercase().contains("ryujinx") {
                "\ntarget process disabled memory inspection (PR_SET_DUMPABLE=0, default in Ryujinx 1.4+); restart Ryujinx with `--core-dumps`, or use `vntext ocr`".to_string()
            } else {
                "\ntarget process disabled memory inspection (PR_SET_DUMPABLE=0 / setcap / sandbox); launch it dumpable or use `vntext ocr`".to_string()
            }
        }
        AccessDenied::DifferentUser { target, mine } => {
            format!("\ntarget process runs as uid {target}, while vntext runs as uid {mine}; use `vntext ocr` or run under the same user")
        }
        AccessDenied::Other => {
            format!("\nreading another process's memory is not allowed here ({}); `vntext doctor` says how to check permissions", proc_debug_info(pid))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Seek, SeekFrom};

    #[test]
    fn access_denied_causes_are_distinguished() {
        assert_eq!(classify_denied(Some("1\n"), Some(1000), Some(1000), 1000), AccessDenied::PtraceScope("1".to_string()));
        assert_eq!(classify_denied(Some("0\n"), Some(1000), Some(0), 1000), AccessDenied::NonDumpable);
        assert_eq!(classify_denied(None, Some(1000), Some(0), 1000), AccessDenied::NonDumpable);
        assert_eq!(classify_denied(Some("0"), Some(1001), Some(1001), 1000), AccessDenied::DifferentUser { target: 1001, mine: 1000 });
        assert_eq!(classify_denied(Some("0"), Some(1000), Some(1000), 1000), AccessDenied::Other);
        assert_eq!(parse_status_uid("Name:\tRyujinx\nUid:\t1000\t1000\t1000\t1000\n"), Some(1000));
    }

    #[test]
    fn shared_backing_is_found_without_pte_and_without_allocating_holes() {
        let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let path = PathBuf::from(format!("/dev/shm/vntext-test-{}-{unique}", std::process::id()));
        let mut file = fs::OpenOptions::new().read(true).write(true).create_new(true).open(&path).unwrap();
        fs::remove_file(&path).unwrap();
        let length = PAGE as usize * 16;
        file.set_len(length as u64).unwrap();
        let marker = b"synthetic shared scenario";
        file.write_at(marker, PAGE * 2).unwrap();
        file.write_at(b"last page", PAGE * 9).unwrap();
        file.seek(SeekFrom::Start(13)).unwrap();
        let before = file.metadata().unwrap();
        let address = unsafe { libc::mmap(std::ptr::null_mut(), length, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, file.as_raw_fd(), 0) };
        assert_ne!(address, libc::MAP_FAILED);
        struct Mapped(*mut libc::c_void, usize);
        impl Drop for Mapped {
            fn drop(&mut self) { unsafe { libc::munmap(self.0, self.1); } }
        }
        let _mapped = Mapped(address, length);
        let p = Proc::open(std::process::id()).unwrap();
        let normal = p.scan_where(false, |m| m.inode == before.ino(), |_, _, _, _| {}).unwrap();
        assert_eq!(normal.bytes, 0, "The new mapping has no present PTEs");
        let mut found = None;
        let shared = p.scan_shared(|m| m.inode == before.ino(), |base, data, _, _| {
            if let Some(at) = memchr::memmem::find(data, marker) {
                found = Some(base + at as u64);
            }
        }).unwrap();
        assert_eq!(found, Some(address as u64 + PAGE * 2));
        assert_eq!(shared.maps, 1);
        assert_eq!(shared.bytes, PAGE * 2);
        assert_eq!(file.metadata().unwrap().blocks(), before.blocks(), "Holes must remain unallocated");
        assert_eq!(file.stream_position().unwrap(), 13, "The target's descriptor offset must not change");
        assert_eq!(p.scan_shared(|_| false, |_, _, _, _| panic!("Excluded mappings must not be read")).unwrap().bytes, 0);
    }
}

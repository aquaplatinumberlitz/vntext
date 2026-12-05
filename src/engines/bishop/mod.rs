//! Profile for BISHOP's own engine (牝教師, 淫獄の放課後, 隷従の制服, ...),
//! whose scripts are "BSXScript" 3.0 to 3.3 files (`bsxx.dat`).
//!
//! The game loads the script file whole and keeps its VM state in one fixed
//! block: a pointer to the script followed by its size, with the program
//! counter and the address of the instruction being executed close by.
//!
//! The file format and the instruction lengths come from
//! https://github.com/crskycode/BSXScript_Tool (BSXScript.cs).

use std::collections::HashMap;

use memchr::memmem;

use super::{Cell, Engine, Passage, Position};
use crate::mem::Proc;

mod text;

const SIGNATURE: &[u8] = b"BSXScript 3.";
const SHOW_MESSAGE: u8 = 0x1D;
const CHOICE: u8 = 0x33;
const WAIT_CHOICE: u8 = 0x34;
/// Shown before each choice of a menu.
const CHOICE_MARK: &str = "▶ ";
/// Fewer messages than this and the "script" is something else.
const MIN_MESSAGES: usize = 50;
/// The VM state is searched this far before and after the script pointer.
const VM_BEFORE: u64 = 0x40;
const VM_AFTER: u64 = 0x200;

/// One "show message" instruction. Offsets are relative to the code block,
/// which is how the VM stores them.
struct Show {
    start: u32,
    end: u32,
    message: usize,
    speaker: Option<usize>,
    /// for a menu, the messages that are its choices; `message` is then unused
    choices: Vec<usize>,
}

pub struct Script {
    version: String,
    data: Vec<u8>,
    shows: Vec<Show>,
    by_start: HashMap<u32, usize>,
    /// menus by where the VM stands while one is up
    by_wait: HashMap<u32, usize>,
    names: Vec<usize>,
    messages: Vec<usize>,
    /// addresses of cells that point at the script followed by its size
    vms: Vec<u64>,
    /// the protagonist's family and given name (`\A` and `\B` in the text)
    family: String,
    given: String,
}

/// Length of every instruction but "show message", by opcode.
fn fixed_length(op: u8) -> Option<usize> {
    Some(match op {
        0x00..=0x02 | 0x0A | 0x0B | 0x1E..=0x32 | 0x35 | 0x37 | 0x39 | 0x3F..=0x41 => 1,
        0x03..=0x09 | 0x34 | 0x36 | 0x38 => 5,
        0x0C..=0x19 | 0x3A..=0x3C => 18,
        0x1A..=0x1C | 0x3D => 12,
        0x33 => 13,
        _ => return None,
    })
}

fn word(data: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().unwrap()) as usize)
}

impl Script {
    fn parse(data: Vec<u8>) -> Option<Script> {
        if !data.starts_with(SIGNATURE) {
            return None;
        }
        let version = String::from_utf8_lossy(&data[..16]).trim_end_matches('\0').to_string();
        let (code_at, code_len) = (word(&data, 0x2C)?, word(&data, 0x30)?);
        let code = data.get(code_at..code_at.checked_add(code_len)?)?;

        // A table of string offsets, counted in UTF-16 units from the start of a block.
        let table = |list_at: usize, bytes: usize, block: usize| -> Option<Vec<usize>> {
            let (list, count, block) = (word(&data, list_at)?, word(&data, bytes)? / 4, word(&data, block)?);
            (0..count).map(|i| Some(block + word(&data, list + 4 * i)? * 2)).collect()
        };
        let names = table(0x88, 0x8C, 0x90)?;
        let messages = table(0x98, 0x9C, 0xA0)?;

        let mut shows = Vec::new();
        let (mut choices, mut menu_at) = (Vec::new(), 0);
        let mut at = 0;
        while at < code.len() {
            let op = code[at];
            if op == SHOW_MESSAGE {
                // 1D | kind: u8 | message: u32 | speaker: u32 (kind > 0) | ...
                let kind = *code.get(at + 1)? as usize;
                let extra = if kind > 1 { 4 * word(code, at + 10)? } else { 0 };
                let len = extra + 4 * kind + 6;
                let message = word(code, at + 2)?;
                let speaker = if kind > 0 { Some(word(code, at + 6)?) } else { None };
                if message < messages.len() && speaker.is_none_or(|s| s < names.len()) {
                    shows.push(Show { start: at as u32, end: (at + len) as u32, message, speaker, choices: Vec::new() });
                }
                at += len;
            } else if op == 0x3E {
                at += 5 + 4 * word(code, at + 1)?;
            } else if op == CHOICE {
                // 33 | number: u32 | ?: u32 | message: u32, once for each
                // choice of a menu, with other instructions in between
                if choices.is_empty() {
                    menu_at = at;
                }
                choices.extend(word(code, at + 9).filter(|message| *message < messages.len()));
                at += fixed_length(op)?;
            } else if op == WAIT_CHOICE {
                // waits for the reader to pick one of the choices given so far
                at += fixed_length(op)?;
                if !choices.is_empty() {
                    let choices = std::mem::take(&mut choices);
                    shows.push(Show { start: menu_at as u32, end: at as u32, message: 0, speaker: None, choices });
                }
            } else {
                at += fixed_length(op)?;
            }
        }
        if shows.len() < MIN_MESSAGES {
            return None;
        }
        let by_start = shows.iter().enumerate().filter(|(_, s)| s.choices.is_empty()).map(|(i, s)| (s.start, i)).collect();
        let by_wait = shows.iter().enumerate().filter(|(_, s)| !s.choices.is_empty()).map(|(i, s)| (s.end, i)).collect();
        Some(Script { version, data, shows, by_start, by_wait, names, messages, vms: Vec::new(), family: String::new(), given: String::new() })
    }

    /// Looks for a loaded script: the signature, then cells that point at
    /// it and are followed by its size. Every such owner is kept so a
    /// non-VM descriptor earlier in memory cannot hide the real VM block.
    fn find(p: &Proc) -> Option<Script> {
        let finder = memmem::Finder::new(SIGNATURE);
        let mut bases: Vec<u64> = Vec::new();
        p.scan(false, |base, data, limit, _| {
            bases.extend(finder.find_iter(data).take_while(|off| *off < limit).map(|off| base + off as u64));
        })
        .ok()?;
        if bases.is_empty() {
            return None;
        }
        let mut owners: Vec<(u64, u64)> = Vec::new();
        p.scan(false, |base, data, limit, _| {
            for (k, cell) in data[..limit & !3].chunks_exact(4).enumerate() {
                let value = u32::from_le_bytes(cell.try_into().unwrap()) as u64;
                if bases.contains(&value) {
                    owners.push((base + k as u64 * 4, value));
                }
            }
        })
        .ok()?;
        for base in bases {
            let mut candidates: Vec<(u64, usize)> = owners
                .iter()
                .filter(|(_, b)| *b == base)
                .filter_map(|(cell, _)| {
                    let mut size = [0u8; 4];
                    (p.read(cell + 4, &mut size) == 4).then_some((*cell, u32::from_le_bytes(size) as usize))
                })
                .filter(|(_, size)| (0x1_0000..=64 << 20).contains(size))
                .collect();
            let mut tried = Vec::new();
            for (_, size) in candidates.clone() {
                if tried.contains(&size) {
                    continue;
                }
                tried.push(size);
                let mut data = vec![0u8; size];
                if p.read(base, &mut data) != size {
                    continue;
                }
                if let Some(mut script) = Script::parse(data) {
                    let (family, given) = protagonist(p).unwrap_or_else(|| ("主人公".to_string(), "主人公".to_string()));
                    candidates.retain(|(_, s)| *s == size);
                    candidates.sort_by_key(|(cell, _)| script.locate_in(p, *cell).is_empty());
                    script.vms = candidates.into_iter().map(|(cell, _)| cell).collect();
                    script.family = family;
                    script.given = given;
                    return Some(script);
                }
            }
        }
        None
    }

    fn locate_in(&self, p: &Proc, vm: u64) -> Vec<Cell> {
        let from = vm.saturating_sub(VM_BEFORE);
        let mut block = vec![0u8; (VM_BEFORE + VM_AFTER) as usize];
        let n = p.read(from, &mut block);
        let cells: Vec<u32> = block[..n & !3].chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
        // while a menu is up the counter stands past the menu instead
        let menu = cells.iter().any(|value| self.by_wait.contains_key(value));
        let found = cells.iter().enumerate().filter(|(_, value)| {
            self.by_start.get(value).is_some_and(|i| menu || cells.contains(&self.shows[*i].end))
        });
        found.map(|(k, _)| Cell { addr: from + k as u64 * 4, trusted: true }).collect()
    }

    fn string(&self, at: usize) -> String {
        let units: Vec<u16> = self.data[at.min(self.data.len())..]
            .chunks_exact(2)
            .map(|u| u16::from_le_bytes([u[0], u[1]]))
            .take_while(|u| *u != 0)
            .collect();
        String::from_utf16_lossy(&units)
    }
}

/// The protagonist's (family, given) name, which the player can change. The
/// game keeps it in `bsxx.ini` in its directory: NUL-separated UTF-16 strings,
/// the third being the given name and the fourth the family name.
fn protagonist(p: &Proc) -> Option<(String, String)> {
    let raw = std::fs::read(p.game_file(|name| name == "bsxx.ini")?).ok()?;
    let units: Vec<u16> = raw.chunks_exact(2).map(|u| u16::from_le_bytes([u[0], u[1]])).collect();
    let mut strings = units.split(|u| *u == 0).map(String::from_utf16_lossy);
    let given = strings.nth(2).filter(|s| !s.is_empty())?;
    let family = strings.next().filter(|s| !s.is_empty())?;
    Some((family, given))
}

pub fn detect(p: &Proc) -> Option<Box<dyn Engine>> {
    Script::find(p).map(|script| Box::new(script) as Box<dyn Engine>)
}

impl Engine for Script {
    fn name(&self) -> String {
        format!("BISHOP ({})", self.version)
    }

    fn len(&self) -> usize {
        self.shows.len()
    }

    fn passage(&self, index: usize) -> Passage {
        let show = &self.shows[index];
        let readable = |stored: &str| text::readable(stored, &self.family, &self.given);
        if !show.choices.is_empty() {
            let labels = show.choices.iter().map(|choice| self.string(self.messages[*choice]));
            let lines: Vec<String> = labels.map(|label| format!("{CHOICE_MARK}{}", readable(&label))).collect();
            return Passage { speaker: None, raw: lines.join("\n"), lines };
        }
        let raw = self.string(self.messages[show.message]);
        let speaker = show.speaker.map(|s| readable(&self.string(self.names[s]))).filter(|s| !s.is_empty());
        Passage { speaker, lines: vec![readable(&raw)], raw }
    }

    /// The VM state does not move, so there is nothing more to find by
    /// searching thoroughly. A cell qualifies while the VM waits on a
    /// message: it holds the start of a "show message" instruction and the
    /// program counter next to it holds that instruction's end.
    fn locate(&self, p: &Proc, _thorough: bool) -> Position {
        let mut cells = Vec::new();
        for vm in &self.vms {
            for cell in self.locate_in(p, *vm) {
                if !cells.iter().any(|c: &Cell| c.addr == cell.addr) {
                    cells.push(cell);
                }
            }
        }
        Position { cells }
    }

    fn read(&self, p: &Proc, addr: u64) -> Option<usize> {
        // The cell keeps the last message while a menu is up; the menu is
        // told by the program counter in the same VM block, which stands just past it.
        if let Some(vm) = self.vms.iter().copied().find(|vm| (vm.saturating_sub(VM_BEFORE)..vm + VM_AFTER).contains(&addr)) {
            let mut block = vec![0u8; (VM_BEFORE + VM_AFTER) as usize];
            let n = p.read(vm.saturating_sub(VM_BEFORE), &mut block);
            let mut cells = block[..n & !3].chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap()));
            if let Some(menu) = cells.find_map(|value| self.by_wait.get(&value)) {
                return Some(*menu);
            }
        }
        let mut cell = [0u8; 4];
        if p.read(addr, &mut cell) != 4 {
            return None;
        }
        self.by_start.get(&u32::from_le_bytes(cell)).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoy_owner_does_not_hide_real_vm_block() {
        let decoy = vec![0u32; 256];
        let mut live = vec![0u32; 256];
        live[24] = 0x100;
        live[25] = 0x10A;
        let script = Script {
            version: "BSXScript 3.3".to_string(),
            data: Vec::new(),
            shows: vec![Show { start: 0x100, end: 0x10A, message: 0, speaker: None, choices: Vec::new() }, Show { start: 0x200, end: 0x220, message: 0, speaker: None, choices: vec![0] }],
            by_start: HashMap::from([(0x100, 0)]),
            by_wait: HashMap::from([(0x220, 1)]),
            names: Vec::new(),
            messages: Vec::new(),
            vms: vec![decoy.as_ptr() as u64 + VM_BEFORE, live.as_ptr() as u64 + VM_BEFORE],
            family: String::new(),
            given: String::new(),
        };
        let p = Proc::open(std::process::id()).unwrap();
        let found = script.locate(&p, false);
        assert_eq!(found.cells.len(), 1);
        assert_eq!(found.cells[0].addr, live.as_ptr() as u64 + 24 * 4);
        assert_eq!(script.read(&p, found.cells[0].addr), Some(0));
        live[26] = 0x220;
        assert_eq!(script.read(&p, found.cells[0].addr), Some(1));
    }
}

//! Real Car Logos for PengVIn: the native counterpart of `carswap.dll` and of the Windows installer.
//!
//! The build script makes the patches from the player's own game (see build.rs). The mod gives them to
//! the title as it reads its archives. No game file is written.

mod cache;
mod carpatch;
mod decode_cache;
mod list;
#[cfg(feature = "profile")]
mod metrics;
mod reads;
#[cfg(test)]
mod real_data;
#[cfg(feature = "profile")]
pub mod trace;

use cache::Cache;
use pengvin_mod::{declare_mod, Host, LogLevel, NativeMod, Utf8};
use reads::Reads;
use std::cell::LazyCell;
use std::ffi::OsStr;
use std::fs::File;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

const NAME: &str = "Real Car Logos";

/// mov al,[rdx+8]; test al,1; sete dl; jmp: "check this archive's signature?" (as in carswap.c)
const CHECK: [u8; 9] = [0x8A, 0x42, 0x08, 0xA8, 0x01, 0x0F, 0x94, 0xC2, 0xE9];
/// The same place once switched off: xor dl,dl; nop in place of sete dl.
const CHECK_OFF: [u8; 9] = [0x8A, 0x42, 0x08, 0xA8, 0x01, 0x30, 0xD2, 0x90, 0xE9];

/// What the mod has to say, also from the title's reads.
#[derive(Default)]
struct Voice {
    /// Gone once the session ends, while a read may still be under way.
    host: Mutex<Option<Host>>,
    /// Shown once the player is in the game: a toast sent while it loads would be over by then.
    toast: Mutex<Option<String>>,
}

impl Voice {
    fn say(&self, level: LogLevel, line: &str) {
        if let Some(host) = *lock(&self.host) {
            host.log(level, line);
        }
    }

    fn toast(&self, line: &str) {
        *lock(&self.toast) = Some(format!("{NAME}: {line}"));
    }

    fn show_toast(&self) {
        let Some(line) = lock(&self.toast).take() else {
            return;
        };
        if let Some(host) = *lock(&self.host) {
            host.toast(&line, 10_000);
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

struct RealCarLogos {
    voice: Arc<Voice>,
    watcher: AtomicU64,
    #[cfg(feature = "profile")]
    profile_reads: Mutex<Option<&'static Reads>>,
}

impl NativeMod for RealCarLogos {
    fn init(host: Host) -> Result<Self, String> {
        if host.title_dir().is_empty() || host.data_dir().is_empty() {
            return Err("PengVIn did not say where the game is".into());
        }
        let cache = Cache {
            game: PathBuf::from(host.title_dir()),
            data: PathBuf::from(host.data_dir()),
        };
        let voice = Voice {
            host: Mutex::new(Some(host)),
            ..Voice::default()
        };
        let this = Self {
            voice: Arc::new(voice),
            watcher: AtomicU64::new(0),
            #[cfg(feature = "profile")]
            profile_reads: Mutex::new(None),
        };
        if let Err(why) = this.use_patches(host, &cache) {
            host.log(
                LogLevel::Error,
                &format!(
                    "the title stays original: {why}. Reinstall the mod to make the patches again"
                ),
            );
            this.voice
                .toast("the logos cannot be used. Reinstall the mod in PengVIn.");
        }
        Ok(this)
    }

    fn tick(&self, _frame: u32, _dt: f64, player_ready: bool) {
        if player_ready {
            self.voice.show_toast();
        }
    }

    fn shutdown(&self) {
        let host = lock(&self.voice.host).take();
        #[cfg(feature = "profile")]
        if let (Some(reads), Some(path)) = (
            *lock(&self.profile_reads),
            std::env::var_os("REAL_CAR_LOGOS_METRICS_PATH"),
        ) {
            if let Err(why) = reads.write_profile_metrics(Path::new(&path)) {
                if let Some(host) = host {
                    host.log(
                        LogLevel::Warn,
                        &format!("profile metrics were not written: {why}"),
                    );
                }
            }
        }
        let watcher = self.watcher.load(Relaxed);
        if let (Some(host), true) = (host, watcher != 0) {
            host.world().unwatch_files(watcher);
        }
    }
}

impl RealCarLogos {
    fn use_patches(&self, host: Host, cache: &Cache) -> Result<(), String> {
        let check = LazyCell::new(|| signature_check_off(host));
        let refuse = |p: &carpatch::Patch| {
            if p.needs_unsigned {
                check.as_ref().err().cloned()
            } else {
                None
            }
        };
        let archives = cache
            .list()
            .and_then(|list| cache.open(&list, refuse, |line| host.log(LogLevel::Warn, line)))
            .map_err(|e| format!("{e:#}"))?;
        let count: usize = archives.iter().map(|a| a.patches.len()).sum();
        if count == 0 {
            return Err("no patch can be used".into());
        }
        let (voice, finder) = (self.voice.clone(), self.voice.clone());
        let log = Box::new(move |level, line: &str| voice.say(level, line));
        let find = Box::new(move |path: &str| {
            let host = *lock(&finder.host);
            title_file(host?, path)
        });
        // Never freed: a read under way may still use it after `unwatch_files`.
        let reads: &'static Reads = Box::leak(Box::new(Reads::new(archives, log, find)));
        #[cfg(feature = "profile")]
        {
            *lock(&self.profile_reads) = Some(reads);
        }
        let watcher = host
            .world()
            .watch_files(&Reads::watcher(), std::ptr::from_ref(reads) as usize);
        self.watcher.store(
            watcher.ok_or("PengVIn refused to follow the title's reads")?,
            Relaxed,
        );
        host.log(LogLevel::Info, &format!("{count} patches ready"));
        Ok(())
    }
}

/// The file the title opens by `path`, which PengVIn may give as a host path or as the title's own.
fn title_file(host: Host, path: &str) -> Option<File> {
    if Path::new(path).is_absolute() {
        if let Ok(file) = File::open(path) {
            return Some(file);
        }
    }
    let session = host.raw().session;
    let mut found = vec![0u8; 4096];
    // SAFETY: `path` and `found` outlive the call, which writes at most `found.len()` bytes.
    let len = unsafe {
        (session.to_host_path)(
            session.ctx,
            Utf8::new(path),
            found.as_mut_ptr(),
            found.len(),
        )
    };
    if len == 0 || len >= found.len() {
        return None;
    }
    File::open(OsStr::from_bytes(&found[..len])).ok()
}

/// Switches off the title's check of its archives' signatures, which a changed table fails. In memory
/// only, before the title starts.
fn signature_check_off(host: Host) -> Result<(), String> {
    let (base, len) = (host.title_base(), host.title_image_size() as usize);
    let find_all = |code: &[u8]| {
        let pattern: Vec<String> = code.iter().map(|b| format!("{b:02X}")).collect();
        host.natives_ext()
            .find_pattern_all(base, len, &pattern.join(" "), 1)
    };
    let (at, count) = find_all(&CHECK);
    if count == 1 {
        let at = at[0];
        // SAFETY: the same length, and a whole instruction (sete dl) becomes two whole ones.
        if !unsafe {
            host.hooks()
                .stage_patch(at + 5, &CHECK[5..8], &CHECK_OFF[5..8])
        } {
            return Err("the signature check could not be switched off".into());
        }
        host.log(
            LogLevel::Info,
            &format!("signature check off in memory (title +{:#x})", at - base),
        );
        return Ok(());
    }
    if count == 0 {
        if let (at, 1) = find_all(&CHECK_OFF) {
            host.log(
                LogLevel::Info,
                &format!("signature check already off (title +{:#x})", at[0] - base),
            );
            return Ok(());
        }
    }
    Err(format!(
        "the signature check was found {count} times in the title"
    ))
}

declare_mod!(RealCarLogos);

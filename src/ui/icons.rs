#![cfg(windows)]
//! Skill / buff icon texture cache.
//!
//! EI's `skillMap` and `buffMap` give us a URL per asset
//! (render.guildwars2.com). On first sight of an ID we spawn a
//! background fetch; once the bytes arrive (or hit the disk cache)
//! the main imgui thread uploads them to a D3D11 texture and stores
//! the SRV pointer for ImGui to consume as a `TextureId`. Lookups
//! that are not yet ready return `None` and callers fall back to
//! their text-only layout.

use std::collections::HashMap;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Mutex;
use std::thread;

use arcdps::imgui::TextureId;
use once_cell::sync::Lazy;
use windows::core::Interface;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11ShaderResourceView, ID3D11Texture2D, D3D11_BIND_SHADER_RESOURCE,
    D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};

use crate::fight_data::FightData;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IconKind { Skill, Buff }

/// Static, stable string keys for assets bundled into the DLL via
/// `include_bytes!`. Class names match GW2 elite-spec / profession
/// display strings exactly (e.g. `"Firebrand"`, `"Guardian"`); the
/// special key `"__logo__"` is the AxiPulse logo PNG.
const BUNDLED_PNGS: &[(&str, &[u8])] = &[
    ("__logo__",     include_bytes!("../assets/axipulse-logo.png")),
    ("__heartbeat__",include_bytes!("../assets/heartbeat.png")),
    ("Amalgam",      include_bytes!("../assets/classes/Amalgam.png")),
    ("Antiquary",    include_bytes!("../assets/classes/Antiquary.png")),
    ("Berserker",    include_bytes!("../assets/classes/Berserker.png")),
    ("Bladesworn",   include_bytes!("../assets/classes/Bladesworn.png")),
    ("Catalyst",     include_bytes!("../assets/classes/Catalyst.png")),
    ("Chronomancer", include_bytes!("../assets/classes/Chronomancer.png")),
    ("Conduit",      include_bytes!("../assets/classes/Conduit.png")),
    ("Daredevil",    include_bytes!("../assets/classes/Daredevil.png")),
    ("Deadeye",      include_bytes!("../assets/classes/Deadeye.png")),
    ("Dragonhunter", include_bytes!("../assets/classes/Dragonhunter.png")),
    ("Druid",        include_bytes!("../assets/classes/Druid.png")),
    ("Elementalist", include_bytes!("../assets/classes/Elementalist.png")),
    ("Engineer",     include_bytes!("../assets/classes/Engineer.png")),
    ("Evoker",       include_bytes!("../assets/classes/Evoker.png")),
    ("Firebrand",    include_bytes!("../assets/classes/Firebrand.png")),
    ("Galeshot",     include_bytes!("../assets/classes/Galeshot.png")),
    ("Guardian",     include_bytes!("../assets/classes/Guardian.png")),
    ("Harbinger",    include_bytes!("../assets/classes/Harbinger.png")),
    ("Herald",       include_bytes!("../assets/classes/Herald.png")),
    ("Holosmith",    include_bytes!("../assets/classes/Holosmith.png")),
    ("Luminary",     include_bytes!("../assets/classes/Luminary.png")),
    ("Mechanist",    include_bytes!("../assets/classes/Mechanist.png")),
    ("Mesmer",       include_bytes!("../assets/classes/Mesmer.png")),
    ("Mirage",       include_bytes!("../assets/classes/Mirage.png")),
    ("Necromancer",  include_bytes!("../assets/classes/Necromancer.png")),
    ("Paragon",      include_bytes!("../assets/classes/Paragon.png")),
    ("Ranger",       include_bytes!("../assets/classes/Ranger.png")),
    ("Reaper",       include_bytes!("../assets/classes/Reaper.png")),
    ("Renegade",     include_bytes!("../assets/classes/Renegade.png")),
    ("Revenant",     include_bytes!("../assets/classes/Revenant.png")),
    ("Ritualist",    include_bytes!("../assets/classes/Ritualist.png")),
    ("Scourge",      include_bytes!("../assets/classes/Scourge.png")),
    ("Scrapper",     include_bytes!("../assets/classes/Scrapper.png")),
    ("Soulbeast",    include_bytes!("../assets/classes/Soulbeast.png")),
    ("Specter",      include_bytes!("../assets/classes/Specter.png")),
    ("Spellbreaker", include_bytes!("../assets/classes/Spellbreaker.png")),
    ("Tempest",      include_bytes!("../assets/classes/Tempest.png")),
    ("Thief",        include_bytes!("../assets/classes/Thief.png")),
    ("Troubadour",   include_bytes!("../assets/classes/Troubadour.png")),
    ("Untamed",      include_bytes!("../assets/classes/Untamed.png")),
    ("Vindicator",   include_bytes!("../assets/classes/Vindicator.png")),
    ("Virtuoso",     include_bytes!("../assets/classes/Virtuoso.png")),
    ("Warrior",      include_bytes!("../assets/classes/Warrior.png")),
    ("Weaver",       include_bytes!("../assets/classes/Weaver.png")),
    ("Willbender",   include_bytes!("../assets/classes/Willbender.png")),
    // Boon / condition art (gw2-class-icons, see scripts/gen-boon-icons.sh).
    ("buff:740",     include_bytes!("../assets/boons/might.png")),
    ("buff:725",     include_bytes!("../assets/boons/fury.png")),
    ("buff:1187",    include_bytes!("../assets/boons/quickness.png")),
    ("buff:30328",   include_bytes!("../assets/boons/alacrity.png")),
    ("buff:717",     include_bytes!("../assets/boons/protection.png")),
    ("buff:718",     include_bytes!("../assets/boons/regeneration.png")),
    ("buff:726",     include_bytes!("../assets/boons/vigor.png")),
    ("buff:743",     include_bytes!("../assets/boons/aegis.png")),
    ("buff:1122",    include_bytes!("../assets/boons/stability.png")),
    ("buff:719",     include_bytes!("../assets/boons/swiftness.png")),
    ("buff:26980",   include_bytes!("../assets/boons/resistance.png")),
    ("buff:873",     include_bytes!("../assets/boons/resolution.png")),
    ("buff:736",     include_bytes!("../assets/boons/bleeding.png")),
    ("buff:737",     include_bytes!("../assets/boons/burning.png")),
    ("buff:861",     include_bytes!("../assets/boons/confusion.png")),
    ("buff:723",     include_bytes!("../assets/boons/poison.png")),
    ("buff:19426",   include_bytes!("../assets/boons/torment.png")),
    ("buff:720",     include_bytes!("../assets/boons/blind.png")),
    ("buff:722",     include_bytes!("../assets/boons/chilled.png")),
    ("buff:721",     include_bytes!("../assets/boons/crippled.png")),
    ("buff:791",     include_bytes!("../assets/boons/fear.png")),
    ("buff:727",     include_bytes!("../assets/boons/immobile.png")),
    ("buff:26766",   include_bytes!("../assets/boons/slow.png")),
    ("buff:27705",   include_bytes!("../assets/boons/taunt.png")),
    ("buff:738",     include_bytes!("../assets/boons/vulnerability.png")),
    ("buff:742",     include_bytes!("../assets/boons/weakness.png")),
];

static BUNDLED: Lazy<Mutex<HashMap<&'static str, BundledState>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));
static BUNDLED_SRVS: Lazy<Mutex<Vec<ID3D11ShaderResourceView>>> =
    Lazy::new(|| Mutex::new(Vec::new()));
/// Ordered preload queue: drains 4 entries per imgui frame inside
/// `drain_pending` so a fresh fight rendering ~40 class chips can't
/// trigger 40 simultaneous `CreateTexture2D` calls. Spreading the
/// uploads across ~12 frames keeps Wine's d3d11 path stable.
static BUNDLED_PRELOAD: Lazy<Mutex<Vec<&'static str>>> = Lazy::new(|| {
    Mutex::new(BUNDLED_PNGS.iter().map(|(k, _)| *k).collect())
});

enum BundledState { Failed, Ready { ptr: usize, aspect: f32 } }

/// Bundled-asset key for a boon/condition buff ID, if we ship art for it.
/// These take precedence over the catalog URL in `lookup`.
fn bundled_buff_key(id: u32) -> Option<&'static str> {
    BUNDLED_PNGS.iter().map(|(k, _)| *k).find(|k| {
        k.strip_prefix("buff:").and_then(|n| n.parse::<u32>().ok()) == Some(id)
    })
}

/// Look up an already-uploaded bundled asset. The actual upload
/// happens incrementally inside `drain_pending`; this function is a
/// pure read and never touches D3D11.
pub fn lookup_bundled(key: &str) -> Option<IconHandle> {
    let static_key = BUNDLED_PNGS.iter().find(|(k, _)| *k == key).map(|(k, _)| *k)?;
    let map = BUNDLED.lock().ok()?;
    map.get(static_key).and_then(|s| match s {
        BundledState::Ready { ptr, aspect } =>
            Some(IconHandle { tex: TextureId::new(*ptr), aspect: *aspect }),
        _ => None,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct IconKey { pub kind: IconKind, pub id: u32 }

#[derive(Clone, Copy)]
pub struct IconHandle { pub tex: TextureId, pub aspect: f32 }

enum State {
    Pending,
    Failed,
    Ready { ptr: usize, aspect: f32 },
}

struct Cache {
    by_key: HashMap<IconKey, State>,
    /// We keep SRVs alive for the lifetime of the process; ImGui holds
    /// raw pointers into these COM objects every frame.
    _srvs: Vec<ID3D11ShaderResourceView>,
}

unsafe impl Send for Cache {}
unsafe impl Sync for Cache {}

static CACHE: Lazy<Mutex<Cache>> = Lazy::new(|| Mutex::new(Cache {
    by_key: HashMap::new(),
    _srvs: Vec::new(),
}));

/// Fully decoded icon: RGBA8 pixels plus dimensions. Decoding (the
/// expensive `image::load_from_memory` PNG walk) happens on the worker
/// thread so the imgui thread only does the cheap D3D11 upload.
struct Decoded { w: u32, h: u32, aspect: f32, rgba: Vec<u8> }

type DownloadResult = (IconKey, Result<Decoded, String>);
type DownloadRequest = (IconKey, String, Option<PathBuf>);

/// Decode PNG/JPEG bytes to RGBA8 + dimensions. Pure CPU work, run on
/// the icon worker thread.
fn decode(bytes: &[u8]) -> Result<Decoded, String> {
    let img = image::load_from_memory(bytes).map_err(|e| e.to_string())?.to_rgba8();
    let (w, h) = (img.width(), img.height());
    let aspect = if h > 0 { w as f32 / h as f32 } else { 1.0 };
    Ok(Decoded { w, h, aspect, rgba: img.into_raw() })
}

struct Chan {
    /// Completed downloads, drained on the imgui thread to upload SRVs.
    rx: Mutex<Receiver<DownloadResult>>,
    /// Requests queued for the single worker thread.
    req_tx: Sender<DownloadRequest>,
}

/// Upper bound on D3D11 uploads per imgui frame. Big fights can yield
/// 100+ unmet skill IDs at once; cramming them all into one frame has
/// crashed the host under Wine. Spreading them across frames keeps the
/// GPU load steady.
const MAX_UPLOADS_PER_FRAME: usize = 4;

static CHAN: Lazy<Chan> = Lazy::new(|| {
    let (result_tx, rx) = mpsc::channel::<DownloadResult>();
    let (req_tx, req_rx) = mpsc::channel::<DownloadRequest>();
    // Single dedicated worker thread runs all HTTP fetches in serial.
    // Replaces the previous "thread::spawn per icon" model which fanned
    // out hundreds of threads at once on big fights.
    thread::Builder::new()
        .name("axipulse-icon-worker".into())
        .spawn(move || {
            for (key, url, path) in req_rx {
                // Try the on-disk cache first. Kept off the imgui thread so
                // a fresh fight's worth of icon reads can't stutter render.
                if let Some(p) = path.as_ref() {
                    if p.exists() {
                        if let Ok(bytes) = std::fs::read(p) {
                            let _ = result_tx.send((key, decode(&bytes)));
                            continue;
                        }
                    }
                }
                match ureq::get(&url).timeout(std::time::Duration::from_secs(20)).call() {
                    Ok(resp) => {
                        let mut bytes: Vec<u8> = Vec::new();
                        if let Err(e) = std::io::copy(&mut resp.into_reader(), &mut bytes) {
                            let _ = result_tx.send((key, Err(e.to_string())));
                            continue;
                        }
                        if let Some(p) = path {
                            if let Some(dir) = p.parent() { let _ = std::fs::create_dir_all(dir); }
                            let _ = std::fs::write(&p, &bytes);
                        }
                        // Decode on this worker thread, not the imgui thread.
                        let _ = result_tx.send((key, decode(&bytes)));
                    }
                    Err(e) => { let _ = result_tx.send((key, Err(e.to_string()))); }
                }
            }
        })
        .ok();
    Chan { rx: Mutex::new(rx), req_tx }
});

/// Look up an icon by `(kind, id)`. Returns `Some` once the texture has
/// been uploaded; in the meantime kicks off a download/disk-load and
/// returns `None` so the caller can fall back to a placeholder.
pub fn lookup(fight: &FightData, key: IconKey) -> Option<IconHandle> {
    // Bundled boon/condition art wins over any catalog URL, for both
    // Buff and Skill keys (condition damage rows carry a buff ID).
    if let Some(k) = bundled_buff_key(key.id) {
        return lookup_bundled(k);
    }
    {
        let cache = CACHE.lock().ok()?;
        if let Some(state) = cache.by_key.get(&key) {
            return match state {
                State::Ready { ptr, aspect } =>
                    Some(IconHandle { tex: TextureId::new(*ptr), aspect: *aspect }),
                _ => None,
            };
        }
    }
    // First sighting — resolve URL.
    let url: Option<String> = match key.kind {
        // Damage entries from condi/boon procs (Burning, Bleeding, …)
        // carry a buff ID and won't appear in the skill catalog — fall
        // back to the buff catalog so the icon still resolves.
        IconKind::Skill => fight.skill_icons.get(&key.id)
            .or_else(|| fight.buff_icons.get(&key.id))
            .cloned(),
        IconKind::Buff  => fight.buff_icons.get(&key.id).cloned(),
    };
    let url = match url {
        Some(u) if !u.is_empty() => u,
        _ => {
            if let Ok(mut c) = CACHE.lock() { c.by_key.insert(key, State::Failed); }
            return None;
        }
    };
    if let Ok(mut c) = CACHE.lock() { c.by_key.insert(key, State::Pending); }

    // Route through the single worker; it tries the disk cache first,
    // then falls back to HTTP. Keeping the disk read off the imgui
    // thread avoids per-fight render stutter on big skill rosters.
    let _ = CHAN.req_tx.send((key, url, disk_path(key)));
    None
}

/// Process any completed downloads. Must be called from the imgui
/// thread (the only place we can safely touch the D3D11 device).
/// Bounded to `MAX_UPLOADS_PER_FRAME` to keep GPU work steady — Wine
/// has crashed when too many SRVs are created in a single frame.
pub fn drain_pending() {
    let device = match arcdps::d3d11_device() {
        Some(d) => d,
        None => return,
    };
    let mut uploaded = 0usize;

    // Step 1: drain a few entries from the bundled preload queue.
    while uploaded < MAX_UPLOADS_PER_FRAME {
        let key = match BUNDLED_PRELOAD.lock() {
            Ok(mut q) => match q.pop() {
                Some(k) => k,
                None => break,
            },
            Err(_) => break,
        };
        let bytes = match BUNDLED_PNGS.iter().find(|(k, _)| *k == key).map(|(_, b)| *b) {
            Some(b) => b,
            None => continue,
        };
        let new_state = match unsafe { upload(&device, bytes) } {
            Ok((srv, aspect)) => {
                let ptr = srv.as_raw() as usize;
                if let Ok(mut s) = BUNDLED_SRVS.lock() { s.push(srv); }
                BundledState::Ready { ptr, aspect }
            }
            Err(e) => {
                log::warn!("axipulse bundled icon upload failed for {key}: {e}");
                BundledState::Failed
            }
        };
        if let Ok(mut m) = BUNDLED.lock() { m.insert(key, new_state); }
        uploaded += 1;
    }

    // Step 2: drain URL-fetched downloads with remaining budget.
    let Ok(rx) = CHAN.rx.lock() else { return };
    loop {
        if uploaded >= MAX_UPLOADS_PER_FRAME { break; }
        let (key, result) = match rx.try_recv() {
            Ok(v) => v,
            Err(_) => break,
        };
        uploaded += 1;
        let new_state = match result {
            Ok(d) => match unsafe { create_srv(&device, d.w, d.h, &d.rgba) } {
                Ok(srv) => {
                    let ptr = srv.as_raw() as usize;
                    let mut c = match CACHE.lock() { Ok(c) => c, Err(_) => continue };
                    c._srvs.push(srv);
                    State::Ready { ptr, aspect: d.aspect }
                }
                Err(e) => {
                    log::warn!("axipulse icon: upload failed for {:?}: {e}", key);
                    State::Failed
                }
            },
            Err(e) => {
                log::warn!("axipulse icon: download failed for {:?}: {e}", key);
                State::Failed
            }
        };
        if let Ok(mut c) = CACHE.lock() { c.by_key.insert(key, new_state); }
    }
}

fn disk_path(key: IconKey) -> Option<PathBuf> {
    let root = std::env::var_os("LOCALAPPDATA")?;
    let kind = match key.kind { IconKind::Skill => "skill", IconKind::Buff => "buff" };
    let mut p = PathBuf::from(root);
    p.push("Axipulse"); p.push("icons");
    p.push(format!("{kind}_{}.png", key.id));
    Some(p)
}

/// Decode + upload in one shot. Used only by the bundled-preload path
/// (decodes ~45 baked-in PNGs once at startup). The per-fight URL path
/// decodes on the worker thread and calls `create_srv` directly.
unsafe fn upload(
    device: &ID3D11Device,
    bytes: &[u8],
) -> Result<(ID3D11ShaderResourceView, f32), Box<dyn std::error::Error>> {
    let d = decode(bytes)?;
    let srv = create_srv(device, d.w, d.h, &d.rgba)?;
    Ok((srv, d.aspect))
}

/// GPU-only: create a texture + SRV from pre-decoded RGBA8 pixels. Must
/// run on the imgui thread (the only place the D3D11 device is safe to
/// touch). No CPU decode happens here.
unsafe fn create_srv(
    device: &ID3D11Device,
    w: u32,
    h: u32,
    pixels: &[u8],
) -> Result<ID3D11ShaderResourceView, Box<dyn std::error::Error>> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        ..Default::default()
    };
    let init_data = D3D11_SUBRESOURCE_DATA {
        pSysMem: pixels.as_ptr() as *const c_void,
        SysMemPitch: w * 4,
        SysMemSlicePitch: 0,
    };
    let mut tex: Option<ID3D11Texture2D> = None;
    device.CreateTexture2D(&desc, Some(&init_data), Some(&mut tex))?;
    let tex = tex.ok_or("CreateTexture2D returned null")?;
    let mut srv: Option<ID3D11ShaderResourceView> = None;
    device.CreateShaderResourceView(&tex, None, Some(&mut srv))?;
    let srv = srv.ok_or("CreateShaderResourceView returned null")?;
    Ok(srv)
}

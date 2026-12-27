use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use crate::AppState;

/// v1 player surface (songs scope): session queue truth. All instant
/// (pure engine calls, no I/O) except `player_prepare`, which runs the real
/// decode→map→decide path once per file. Audio output wiring is the
/// end-to-end prototype slice — not here.
#[tauri::command]
pub(crate) fn player_open(
    state: tauri::State<'_, AppState>,
    total_secs: f64,
    chunk_secs: f64,
) -> u64 {
    state
        .player_sessions
        .lock()
        .map(|mut s| s.open(total_secs, chunk_secs))
        .unwrap_or(u64::MAX)
}

#[tauri::command]
pub(crate) fn player_status(
    state: tauri::State<'_, AppState>,
    id: u64,
    pos: f64,
) -> Result<serde_json::Value, String> {
    let sessions = state.player_sessions.lock().map_err(|e| e.to_string())?;
    let e = sessions
        .get(id)
        .ok_or_else(|| "unknown player session".to_string())?;
    Ok(serde_json::json!({
        "chunks": e.chunk_count(),
        "chunk": e.chunk_of(pos),
        "states": e.states_snapshot(),
        "can_start": e.can_start(),
        "frozen": e.exhausted(pos),
        "next_needed": e.next_needed(pos),
    }))
}

#[tauri::command]
pub(crate) fn player_advance(
    state: tauri::State<'_, AppState>,
    id: u64,
    pos: f64,
) -> Result<usize, String> {
    let mut sessions = state.player_sessions.lock().map_err(|e| e.to_string())?;
    let e = sessions
        .get_mut(id)
        .ok_or_else(|| "unknown player session".to_string())?;
    Ok(e.consume_through(pos))
}

#[tauri::command]
pub(crate) fn player_seek(
    state: tauri::State<'_, AppState>,
    id: u64,
    pos: f64,
) -> Result<crate::player::SeekAction, String> {
    let sessions = state.player_sessions.lock().map_err(|e| e.to_string())?;
    let e = sessions
        .get(id)
        .ok_or_else(|| "unknown player session".to_string())?;
    Ok(e.seek(pos))
}

#[tauri::command]
pub(crate) fn player_close(state: tauri::State<'_, AppState>, id: u64) -> bool {
    state
        .player_sessions
        .lock()
        .map(|mut s| s.close(id))
        .unwrap_or(false)
}

pub(crate) static PLAYER_SCRATCH_SEQ: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

/// Decode `input` into a unique per-call scratch dir and read the stereo mix.
///
/// F-P1-19: unique `hl_player_{pid}_{id}_{seq}` prevents parallel `player_prepare`
/// calls from deleting each other's scratch dir mid-ffmpeg.
pub(crate) fn read_normalized_mix(
    input: &Path,
    id: u64,
) -> Result<(Vec<f32>, Vec<f32>, u32), String> {
    let seq = PLAYER_SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let work =
        std::env::temp_dir().join(format!("hl_player_{}_{}_{}", std::process::id(), id, seq));
    let _scratch = crate::scratch::ScratchGuard::new(&work);
    let normalized = crate::media::normalize_for_engine(input, &work).map_err(|e| e.to_string())?;
    crate::separator::read_wav_stereo(&normalized).map_err(|e| e.to_string())
}

/// Precompute the real position map of a file (decode + silence map +
/// decision over every chunk). Async + worker (ffmpeg + full scan); returns
/// absolute mute/duck ranges plus the per-minute cost evidence.
/// Marks every chunk of session `id` Ready on success, so `player_status`
/// stops reporting the stale "waiting for chunks" freeze after the map is
/// built (field defect 3: status must reflect reality).
#[tauri::command]
pub(crate) async fn player_prepare(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    id: u64,
    path: String,
    chunk_secs: f64,
) -> Result<serde_json::Value, String> {
    // F-P2-16: reject non-finite or sub-second chunk_secs before spawning work.
    if !chunk_secs.is_finite() || chunk_secs < 1.0 {
        return Err("chunk_secs must be a finite number >= 1.0".to_string());
    }
    // Fail fast on an unknown session — never run ffmpeg for a dead id.
    let store = state.player_sessions.clone();
    {
        let sessions = store.lock().map_err(|e| e.to_string())?;
        if sessions.get(id).is_none() {
            return Err("unknown player session".to_string());
        }
    }
    let handed = path.clone();
    let rep = tauri::async_runtime::spawn_blocking(move || {
        let input = PathBuf::from(&path);
        let (l, r, sr) = read_normalized_mix(&input, id)?;
        let rep = crate::v1proto::build_position_map(
            &l,
            &r,
            sr,
            chunk_secs,
            &crate::decide::DecideConfig::default(),
        );
        tracing::debug!(target: "player", "position map built in {:.1}ms", rep.total_ms);
        Ok::<_, String>(serde_json::json!({
            "total_secs": rep.total_audio_secs,
            "chunks": rep.chunks,
            "muted_fraction": rep.muted_fraction,
            "ducked_fraction": rep.ducked_fraction,
            "minute_cost_ms": rep.minute_cost_ms,
        }))
    })
    .await
    .map_err(|e| format!("prepare worker failed: {e}"))??;
    // The map covers the whole file — verify the session is still alive BEFORE
    // granting asset protocol scope (F-P1-19).
    let marked = {
        let mut sessions = store.lock().map_err(|e| e.to_string())?;
        match sessions.get_mut(id) {
            Some(e) => {
                e.mark_all_ready();
                e.chunk_count()
            }
            None => return Err("unknown player session".to_string()),
        }
    };
    if let Err(e) = crate::ipc_guard::allow_asset_for_frontend(&app, Path::new(&handed)) {
        tracing::error!(target: "app", "نطاق الأصول: {e}");
    }
    let mut out = rep;
    if let Some(obj) = out.as_object_mut() {
        obj.insert("marked_ready".to_string(), serde_json::json!(marked));
    }
    Ok(out)
}

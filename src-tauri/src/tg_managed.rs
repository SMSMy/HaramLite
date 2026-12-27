//! البند 10 (0.3.2): دعم Telegram Managed Bots عبر وسيط `tg.haramlite.com`
//! (الاقتران بالباركود + جلسة CLI + تدوير التوكن مع الحفظ الذرّي قبل `ack`).

use std::fmt::Write as _;
use std::path::Path;
use std::time::Duration;

use qrcode::{Color, QrCode};
use serde::Deserialize;
use serde_json::json;

use crate::settings::{self, Settings};

pub const DEFAULT_BROKER_URL: &str = "https://tg.haramlite.com";
/// القيمة الموحّدة لحجب الأسرار في مخرجات `Debug` (معرّفة هنا لتبقى وحدة
/// `telegram.rs` خالية من قوسين حرفيّين في نصوص الإنتاج).
pub(crate) const REDACTED: &str = "[REDACTED]";
pub const PAIR_EXPIRES_MIN_SECS: u64 = 60;
pub const PAIR_EXPIRES_MAX_SECS: u64 = 3600;
const HTTP_TIMEOUT: Duration = Duration::from_secs(25);

fn is_loopback_broker_host(parsed: &url::Url) -> bool {
    match parsed.host() {
        Some(url::Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

/// التحقق من رابط الوسيط: `https://` دائماً، ولا يُسمح بـ`http://` إلا على
/// loopback (`localhost` / `127.0.0.1` / `::1`) للاختبار المحلي (`F-P2-17`).
pub fn validate_broker_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("رابط وسيط الربط فارغ".into());
    }
    if trimmed.contains('\\') || trimmed.chars().any(|c| c.is_control()) {
        return Err("رابط وسيط الربط يحتوي على محارف غير صالحة".into());
    }
    let parsed = url::Url::parse(trimmed).map_err(|_| "رابط وسيط الربط غير صالح".to_string())?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("رابط وسيط الربط لا يقبل بيانات اعتماد داخل العنوان".into());
    }
    if parsed.host().is_none() {
        return Err("رابط وسيط الربط بلا مضيف".into());
    }
    match parsed.scheme() {
        "https" => Ok(trimmed.trim_end_matches('/').to_string()),
        "http" if is_loopback_broker_host(&parsed) => Ok(trimmed.trim_end_matches('/').to_string()),
        _ => Err("رابط وسيط الربط يجب أن يستخدم https:// حصراً".into()),
    }
}

pub fn broker_url() -> String {
    match std::env::var("HARAMLITE_TG_BROKER_URL") {
        Ok(v) if !v.trim().is_empty() => match validate_broker_url(&v) {
            Ok(valid) => valid,
            Err(reason) => {
                tracing::warn!(
                    target: "telegram",
                    "تجاهل HARAMLITE_TG_BROKER_URL غير الآمن ({reason}) والعودة إلى الوسيط الافتراضي"
                );
                DEFAULT_BROKER_URL.to_string()
            }
        },
        _ => DEFAULT_BROKER_URL.to_string(),
    }
}

#[derive(Clone, Deserialize, PartialEq, Eq)]
pub struct PairStart {
    pub nonce: String,
    pub secret: String,
    pub qr_url: String,
    pub expires_in: u64,
}

impl std::fmt::Debug for PairStart {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PairStart")
            .field("nonce", &self.nonce)
            .field("secret", &REDACTED)
            .field("qr_url", &self.qr_url)
            .field("expires_in", &self.expires_in)
            .finish()
    }
}

#[derive(Clone, Deserialize, PartialEq, Eq)]
pub struct PairedPayload {
    pub bot_token: String,
    pub bot_user_id: i64,
    pub owner_user_id: i64,
    pub rotate_token: String,
}

impl std::fmt::Debug for PairedPayload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PairedPayload")
            .field("bot_token", &REDACTED)
            .field("bot_user_id", &self.bot_user_id)
            .field("owner_user_id", &self.owner_user_id)
            .field("rotate_token", &REDACTED)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PollOutcome {
    AwaitingStart,
    Pending,
    Delivered(PairedPayload),
    Expired,
    RetryLater { retry_after: u64 },
}

#[derive(Clone, Deserialize, PartialEq, Eq)]
pub struct RotatedTokens {
    pub bot_token: String,
    pub rotate_token: String,
}

impl std::fmt::Debug for RotatedTokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RotatedTokens")
            .field("bot_token", &REDACTED)
            .field("rotate_token", &REDACTED)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RotateOutcome {
    Rotated(RotatedTokens),
    InFlight { retry_after: u64 },
    Cooldown { retry_after: u64 },
    Unauthorized,
    NotFound,
    Transient { retry_after: u64, detail: String },
}

#[derive(Debug, Clone)]
pub enum RotateAttempt {
    Rotated(Box<Settings>),
    RetryLater { retry_after: u64, detail: String },
    Fatal(String),
}

#[derive(Clone)]
struct ActivePairSession {
    nonce: String,
    secret: String,
}

impl std::fmt::Debug for ActivePairSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ActivePairSession")
            .field("nonce", &self.nonce)
            .field("secret", &REDACTED)
            .finish()
    }
}

fn validate_secret_token(value: &str, max_len: usize, require_colon: bool) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.len() > max_len {
        return false;
    }
    if trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    if require_colon {
        let Some((id, rest)) = trimmed.split_once(':') else {
            return false;
        };
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) || rest.is_empty() {
            return false;
        }
    }
    true
}

pub fn validate_pair_start(started: &PairStart) -> Result<(), String> {
    if !validate_secret_token(&started.nonce, 256, false)
        || !validate_secret_token(&started.secret, 512, false)
    {
        return Err("استجابة بدء الربط تحتوي على رموز غير صالحة".into());
    }
    let qr = started.qr_url.trim();
    if qr.is_empty() || qr.len() > 2048 || qr.contains('\\') || qr.chars().any(|c| c.is_control()) {
        return Err("رابط QR من وسيط الربط غير صالح".into());
    }
    let parsed = url::Url::parse(qr).map_err(|_| "رابط QR من وسيط الربط غير صالح".to_string())?;
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("رابط QR من وسيط الربط غير صالح".into());
    }
    let valid_host = matches!(
        parsed.host(),
        Some(url::Host::Domain(d))
            if d.eq_ignore_ascii_case("t.me") || d.eq_ignore_ascii_case("telegram.me")
    );
    if !valid_host || parsed.path().len() <= 1 {
        return Err("رابط QR من وسيط الربط غير صالح".into());
    }
    if !(PAIR_EXPIRES_MIN_SECS..=PAIR_EXPIRES_MAX_SECS).contains(&started.expires_in) {
        return Err(format!(
            "مهلة جلسة الربط خارج الحدود المسموحة ({PAIR_EXPIRES_MIN_SECS}..={PAIR_EXPIRES_MAX_SECS} ثانية)"
        ));
    }
    Ok(())
}

pub fn validate_paired_payload(payload: &PairedPayload) -> Result<(), String> {
    if payload.bot_user_id <= 0 || payload.owner_user_id <= 0 {
        return Err("معرّفات البوت أو المالك المستلمة غير صالحة".into());
    }
    if !validate_secret_token(&payload.bot_token, 256, true) {
        return Err("توكن البوت المستلم غير صالح".into());
    }
    if !validate_secret_token(&payload.rotate_token, 512, false) {
        return Err("توكن التدوير المستلم غير صالح".into());
    }
    Ok(())
}

fn active_pair_session() -> &'static std::sync::Mutex<(u64, Option<ActivePairSession>)> {
    static SESSION: std::sync::OnceLock<std::sync::Mutex<(u64, Option<ActivePairSession>)>> =
        std::sync::OnceLock::new();
    SESSION.get_or_init(|| std::sync::Mutex::new((0, None)))
}

pub fn begin_pair_generation() -> u64 {
    if let Ok(mut g) = active_pair_session().lock() {
        g.0 = g.0.wrapping_add(1);
        g.1 = None;
        return g.0;
    }
    0
}

pub fn set_active_pair_session_if_current(gen: u64, nonce: String, secret: String) -> bool {
    if let Ok(mut g) = active_pair_session().lock() {
        if g.0 == gen {
            g.1 = Some(ActivePairSession { nonce, secret });
            return true;
        }
    }
    false
}

pub fn get_active_pair_session() -> Option<(String, String)> {
    active_pair_session()
        .lock()
        .ok()
        .and_then(|g| g.1.as_ref().map(|s| (s.nonce.clone(), s.secret.clone())))
}

pub fn clear_active_pair_session() {
    if let Ok(mut g) = active_pair_session().lock() {
        g.0 = g.0.wrapping_add(1);
        g.1 = None;
    }
}

fn redact_secrets(secrets: &[&str], msg: String) -> String {
    let mut out = msg;
    for s in secrets {
        if !s.is_empty() {
            out = out.replace(s, "<محجوب>");
        }
    }
    out
}

fn endpoint(base_url: &str, path: &str) -> String {
    format!("{}{}", base_url.trim_end_matches('/'), path)
}

pub fn start_managed_pairing(base_url: &str) -> Result<PairStart, String> {
    let base = validate_broker_url(base_url)?;
    let url = endpoint(&base, "/tg/pair/start");
    let resp = ureq::post(&url)
        .config()
        .timeout_global(Some(HTTP_TIMEOUT))
        .build()
        .header("Content-Type", "application/json")
        .send("{}")
        .map_err(|e| format!("تعذر بدء جلسة الربط التلقائي: {e}"))?;
    let started = resp
        .into_body()
        .read_json::<PairStart>()
        .map_err(|e| format!("استجابة غير صالحة من وسيط الربط: {e}"))?;
    validate_pair_start(&started)?;
    Ok(started)
}

pub fn poll_managed_pairing(
    base_url: &str,
    nonce: &str,
    secret: &str,
) -> Result<PollOutcome, String> {
    let url = endpoint(base_url, "/tg/pair/poll");
    let resp = ureq::post(&url)
        .config()
        .timeout_global(Some(HTTP_TIMEOUT))
        .http_status_as_error(false)
        .build()
        .header("Content-Type", "application/json")
        .header("Authorization", &format!("Bearer {secret}"))
        .send_json(json!({ "nonce": nonce }));

    match resp {
        Ok(r) => {
            let code = r.status().as_u16();
            if code == 404 || code == 410 {
                return Ok(PollOutcome::Expired);
            }
            if code == 429 {
                return Ok(PollOutcome::RetryLater {
                    retry_after: parse_retry_after(r, 5),
                });
            }
            if !(200..=299).contains(&code) {
                return Err(redact_secrets(
                    &[secret],
                    format!("فشل استطلاع جلسة الربط (HTTP {code})"),
                ));
            }
            let v: serde_json::Value = r.into_body().read_json().map_err(|e| {
                redact_secrets(&[secret], format!("تعذر قراءة استجابة الاستطلاع: {e}"))
            })?;
            match v.get("status").and_then(|s| s.as_str()).unwrap_or("") {
                "awaiting_start" => Ok(PollOutcome::AwaitingStart),
                "pending" => Ok(PollOutcome::Pending),
                "expired" => Ok(PollOutcome::Expired),
                "delivered" => {
                    let payload: PairedPayload = serde_json::from_value(v).map_err(|e| {
                        redact_secrets(
                            &[secret],
                            format!("بيانات الاقتران المستلمة غير مكتملة: {e}"),
                        )
                    })?;
                    validate_paired_payload(&payload)?;
                    Ok(PollOutcome::Delivered(payload))
                }
                other => Err(redact_secrets(
                    &[secret],
                    format!("حالة غير متوقعة من وسيط الربط: {other}"),
                )),
            }
        }
        Err(e) => Err(redact_secrets(
            &[secret],
            format!("تعذر الاتصال بوسيط الربط: {e}"),
        )),
    }
}

pub fn ack_managed_pairing(base_url: &str, nonce: &str, secret: &str) -> Result<(), String> {
    let url = endpoint(base_url, "/tg/pair/ack");
    let resp = ureq::post(&url)
        .config()
        .timeout_global(Some(HTTP_TIMEOUT))
        .http_status_as_error(false)
        .build()
        .header("Content-Type", "application/json")
        .header("Authorization", &format!("Bearer {secret}"))
        .send_json(json!({ "nonce": nonce }));

    match resp {
        Ok(r) => {
            let code = r.status().as_u16();
            if (200..=299).contains(&code) {
                Ok(())
            } else {
                Err(format!("فشل تأكيد استلام الاقتران (HTTP {code})"))
            }
        }
        Err(e) => Err(redact_secrets(
            &[secret],
            format!("تعذر تأكيد استلام الاقتران: {e}"),
        )),
    }
}

fn parse_retry_after(mut resp: ureq::http::Response<ureq::Body>, fallback: u64) -> u64 {
    let header_val = resp
        .headers()
        .get("Retry-After")
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.trim().parse::<u64>().ok());
    if let Some(secs) = header_val {
        return secs.max(1);
    }
    if let Ok(v) = resp.body_mut().read_json::<serde_json::Value>() {
        if let Some(secs) = v.get("retry_after").and_then(|n| n.as_u64()) {
            return secs.max(1);
        }
    }
    fallback
}

pub fn replace_managed_token(
    base_url: &str,
    bot_user_id: i64,
    rotate_token: &str,
) -> Result<RotateOutcome, String> {
    let url = endpoint(base_url, "/tg/token/replace");
    let resp = ureq::post(&url)
        .config()
        .timeout_global(Some(HTTP_TIMEOUT))
        .http_status_as_error(false)
        .build()
        .header("Content-Type", "application/json")
        .header("Authorization", &format!("Bearer {rotate_token}"))
        .send_json(json!({ "bot_user_id": bot_user_id }));

    match resp {
        Ok(r) => {
            let code = r.status().as_u16();
            match code {
                200..=299 => {
                    let tokens: RotatedTokens = r.into_body().read_json().map_err(|e| {
                        redact_secrets(&[rotate_token], format!("استجابة تدوير غير صالحة: {e}"))
                    })?;
                    if !validate_secret_token(&tokens.bot_token, 256, true)
                        || !validate_secret_token(&tokens.rotate_token, 512, false)
                    {
                        return Err("أعاد الوسيط توكناً غير صالح عند التدوير".into());
                    }
                    Ok(RotateOutcome::Rotated(tokens))
                }
                409 => Ok(RotateOutcome::InFlight {
                    retry_after: parse_retry_after(r, 15),
                }),
                429 => Ok(RotateOutcome::Cooldown {
                    retry_after: parse_retry_after(r, 60),
                }),
                401 => Ok(RotateOutcome::Unauthorized),
                404 => Ok(RotateOutcome::NotFound),
                500..=599 => Ok(RotateOutcome::Transient {
                    retry_after: parse_retry_after(r, 15),
                    detail: redact_secrets(
                        &[rotate_token],
                        format!("خطأ مؤقت من وسيط التدوير (HTTP {code})"),
                    ),
                }),
                _ => Err(redact_secrets(
                    &[rotate_token],
                    format!("فشل تدوير توكن البوت (HTTP {code})"),
                )),
            }
        }
        Err(e) => Ok(RotateOutcome::Transient {
            retry_after: 15,
            detail: redact_secrets(&[rotate_token], format!("تعذر الاتصال بوسيط التدوير: {e}")),
        }),
    }
}

pub fn ack_managed_rotation(
    base_url: &str,
    bot_user_id: i64,
    new_rotate_token: &str,
) -> Result<(), String> {
    let url = endpoint(base_url, "/tg/token/ack");
    let resp = ureq::post(&url)
        .config()
        .timeout_global(Some(HTTP_TIMEOUT))
        .http_status_as_error(false)
        .build()
        .header("Content-Type", "application/json")
        .header("Authorization", &format!("Bearer {new_rotate_token}"))
        .send_json(json!({ "bot_user_id": bot_user_id }));

    match resp {
        Ok(r) => {
            let code = r.status().as_u16();
            if (200..=299).contains(&code) {
                Ok(())
            } else {
                Err(format!("فشل تأكيد التدوير (HTTP {code})"))
            }
        }
        Err(e) => Err(redact_secrets(
            &[new_rotate_token],
            format!("تعذر تأكيد التدوير: {e}"),
        )),
    }
}

/// تعبئة حقول البوت المُدار داخل `Settings` مع إبقاء `telegram_user_id` للمالك البشري.
pub fn apply_paired_payload(s: &mut Settings, payload: &PairedPayload) {
    s.telegram_enabled = true;
    s.telegram_token = payload.bot_token.clone();
    s.telegram_user_id = payload.owner_user_id.to_string();
    s.telegram_managed = true;
    s.telegram_managed_bot_id = payload.bot_user_id.to_string();
    s.telegram_rotate_token = payload.rotate_token.clone();
}

/// حفظ بيانات الاقتران ذرّياً بـ DPAPI أولاً، ثم إرسال `/tg/pair/ack` بعد تمام الحفظ فقط.
pub fn save_paired_bot_and_ack(
    app_data: &Path,
    base_url: &str,
    nonce: &str,
    secret: &str,
    payload: &PairedPayload,
) -> Result<Settings, String> {
    let mut updated = settings::load(app_data);
    apply_paired_payload(&mut updated, payload);
    settings::save(app_data, &updated).map_err(|e| {
        redact_secrets(
            &[secret, &payload.bot_token, &payload.rotate_token],
            format!("فشل حفظ إعدادات البوت المُدار على القرص: {e}"),
        )
    })?;
    if let Err(e) = ack_managed_pairing(base_url, nonce, secret) {
        tracing::warn!(target: "telegram", "تم حفظ الاقتران محلياً وتعذّر إرسال ack للوسيط: {e}");
    }
    Ok(updated)
}

/// تدوير توكن البوت المُدار مع التمييز الصريح بين التعارض/المهلة القابلة لإعادة المحاولة (409/429) والأخطاء النهائية.
pub fn try_rotate_managed_bot_and_ack(app_data: &Path, base_url: &str) -> RotateAttempt {
    try_rotate_managed_bot_and_ack_with_publish(app_data, base_url, |_| {})
}

/// مثل [`try_rotate_managed_bot_and_ack`] لكن ينفّذ `on_saved` بينما قفل
/// `settings::write_lock` ما يزال ممسوكاً فور نجاح الكتابة على القرص (`F-P1-18`).
pub fn try_rotate_managed_bot_and_ack_with_publish(
    app_data: &Path,
    base_url: &str,
    on_saved: impl FnOnce(&Settings),
) -> RotateAttempt {
    let s = settings::load(app_data);
    if !s.telegram_managed {
        return RotateAttempt::Fatal("البوت الحالي مضبوط بتوكن يدوي وليس بوتاً مُداراً.".into());
    }
    let bot_id = match s
        .telegram_managed_bot_id
        .trim()
        .parse::<i64>()
        .ok()
        .filter(|&id| id > 0)
    {
        Some(id) => id,
        None => return RotateAttempt::Fatal("معرّف البوت المُدار مفقود أو غير صالح.".into()),
    };
    let rotate_token = s.telegram_rotate_token.trim().to_string();
    if rotate_token.is_empty() {
        return RotateAttempt::Fatal("مفتاح التدوير غير متوفر محلياً — أعد الاقتران عبر QR.".into());
    }

    match replace_managed_token(base_url, bot_id, &rotate_token) {
        Ok(RotateOutcome::Rotated(tokens)) => {
            let _lock = settings::write_lock()
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let mut latest = settings::load(app_data);
            if !latest.telegram_managed
                || latest.telegram_managed_bot_id.trim() != bot_id.to_string()
            {
                return RotateAttempt::Fatal(redact_secrets(
                    &[
                        &rotate_token,
                        &s.telegram_token,
                        &tokens.bot_token,
                        &tokens.rotate_token,
                    ],
                    "تغيّرت إعدادات البوت المُدار أثناء التدوير — لم يُكتب التوكن الجديد.".into(),
                ));
            }
            latest.telegram_token = tokens.bot_token;
            latest.telegram_rotate_token = tokens.rotate_token.clone();
            if let Err(e) = settings::save(app_data, &latest) {
                return RotateAttempt::Fatal(redact_secrets(
                    &[&rotate_token, &latest.telegram_token, &tokens.rotate_token],
                    format!("فشل حفظ التوكن المدوَّر على القرص: {e}"),
                ));
            }
            on_saved(&latest);
            drop(_lock);
            if let Err(e) = ack_managed_rotation(base_url, bot_id, &tokens.rotate_token) {
                tracing::warn!(
                    target: "telegram",
                    "تم حفظ التوكن المدوَّر محلياً وتعذّر إرسال token/ack (الخانة الثنائية تحفظه): {e}"
                );
            }
            RotateAttempt::Rotated(Box::new(latest))
        }
        Ok(RotateOutcome::InFlight { retry_after }) => RotateAttempt::RetryLater {
            retry_after,
            detail: format!(
                "عملية تدوير أخرى قيد التنفيذ حالياً — أعد المحاولة بعد {retry_after} ثانية."
            ),
        },
        Ok(RotateOutcome::Cooldown { retry_after }) => RotateAttempt::RetryLater {
            retry_after,
            detail: format!(
                "تم تدوير التوكن حديثاً — يُرجى الانتظار {retry_after} ثانية قبل التدوير مجدداً."
            ),
        },
        Ok(RotateOutcome::Unauthorized) => RotateAttempt::Fatal(
            "رفض الوسيط مفتاح التدوير (قد يكون البوت أُعيد ربطه من جهاز آخر). أعد الاقتران عبر QR."
                .into(),
        ),
        Ok(RotateOutcome::NotFound) => {
            RotateAttempt::Fatal("البوت المُدار غير مسجَّل لدى الوسيط. أعد الاقتران عبر QR.".into())
        }
        Ok(RotateOutcome::Transient {
            retry_after,
            detail,
        }) => RotateAttempt::RetryLater {
            retry_after,
            detail,
        },
        Err(e) => RotateAttempt::Fatal(redact_secrets(&[&rotate_token], e)),
    }
}

/// تدوير توكن البوت المُدار: حفظ التوكنين ذرّياً بـ DPAPI أولاً، ثم إرسال `/tg/token/ack` فقط بعد نجاح الحفظ.
pub fn rotate_managed_bot_and_ack(app_data: &Path, base_url: &str) -> Result<Settings, String> {
    match try_rotate_managed_bot_and_ack(app_data, base_url) {
        RotateAttempt::Rotated(s) => Ok(*s),
        RotateAttempt::RetryLater { detail, .. } | RotateAttempt::Fatal(detail) => Err(detail),
    }
}

/// توليد رمز QR بنصف الكتل UTF-8 للعرض المباشر في الطرفية (بهامش أبيض للالتقاط الموثوق).
pub fn render_qr_terminal(data: &str) -> Result<String, String> {
    let code =
        QrCode::new(data.as_bytes()).map_err(|e| format!("تعذر توليد رمز QR للطرفية: {e}"))?;
    let w = code.width();
    let colors = code.to_colors();
    let quiet = 1usize;
    let total = w + quiet * 2;
    let is_light = |x: usize, y: usize| -> bool {
        if x < quiet || y < quiet || x >= quiet + w || y >= quiet + w {
            return true;
        }
        colors[(y - quiet) * w + (x - quiet)] == Color::Light
    };

    let mut out = String::new();
    let mut y = 0usize;
    while y < total {
        for x in 0..total {
            let top = is_light(x, y);
            let bot = if y + 1 < total {
                is_light(x, y + 1)
            } else {
                true
            };
            let ch = match (top, bot) {
                (true, true) => '█',
                (true, false) => '▀',
                (false, true) => '▄',
                (false, false) => ' ',
            };
            out.push(ch);
        }
        out.push('\n');
        y += 2;
    }
    Ok(out)
}

/// توليد SVG محلي آمن للعرض في الواجهة دون أي سكربت أو اتصال خارجي (يحترم CSP).
pub fn render_qr_svg(data: &str) -> Result<String, String> {
    let code = QrCode::new(data.as_bytes()).map_err(|e| format!("تعذر توليد SVG لرمز QR: {e}"))?;
    let w = code.width();
    let colors = code.to_colors();
    let quiet = 2usize;
    let total = w + quiet * 2;

    let mut path = String::with_capacity(w * w * 4);
    for y in 0..w {
        let mut x = 0usize;
        while x < w {
            if colors[y * w + x] == Color::Dark {
                let start = x;
                while x < w && colors[y * w + x] == Color::Dark {
                    x += 1;
                }
                let run = x - start;
                let _ = write!(path, "M{},{}h{}v1h-{}z", start + quiet, y + quiet, run, run);
            } else {
                x += 1;
            }
        }
    }

    Ok(format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {total} {total}" width="210" height="210" shape-rendering="crispEdges" role="img" aria-label="Telegram QR"><rect width="100%" height="100%" fill="#ffffff"/><path fill="#111111" d="{path}"/></svg>"##
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    struct RecordedReq {
        path: String,
        auth: Option<String>,
        body: String,
    }

    fn spawn_mock_broker<F>(
        expected_reqs: usize,
        handler: F,
    ) -> (
        String,
        Arc<Mutex<Vec<RecordedReq>>>,
        std::thread::JoinHandle<()>,
    )
    where
        F: Fn(&str, Option<&str>, &str) -> (u16, Vec<(String, String)>, String) + Send + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_clone = seen.clone();

        let join = std::thread::spawn(move || {
            for _ in 0..expected_reqs {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0u8; 8192];
                let mut raw = Vec::new();
                loop {
                    let n = stream.read(&mut buf).unwrap();
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&buf[..n]);
                    let s = String::from_utf8_lossy(&raw);
                    if let Some(hdr_end) = s.find("\r\n\r\n") {
                        let hdrs = &s[..hdr_end];
                        let content_len = hdrs
                            .lines()
                            .find_map(|l| {
                                let (k, v) = l.split_once(':')?;
                                k.eq_ignore_ascii_case("content-length")
                                    .then(|| v.trim().parse::<usize>().ok())
                                    .flatten()
                            })
                            .unwrap_or(0);
                        if raw.len() >= hdr_end + 4 + content_len {
                            break;
                        }
                    }
                }
                let text = String::from_utf8_lossy(&raw).into_owned();
                let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
                let mut lines = head.lines();
                let req_line = lines.next().unwrap_or("");
                let path = req_line.split_whitespace().nth(1).unwrap_or("").to_string();
                let auth = lines.find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    k.eq_ignore_ascii_case("authorization")
                        .then(|| v.trim().to_string())
                });
                let (status, extra_hdrs, resp_body) = handler(&path, auth.as_deref(), body);
                seen_clone.lock().unwrap().push(RecordedReq {
                    path,
                    auth,
                    body: body.to_string(),
                });
                let mut hdr_block = format!(
                    "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
                    resp_body.len()
                );
                for (k, v) in extra_hdrs {
                    hdr_block.push_str(&format!("{k}: {v}\r\n"));
                }
                hdr_block.push_str("\r\n");
                stream.write_all(hdr_block.as_bytes()).unwrap();
                stream.write_all(resp_body.as_bytes()).unwrap();
            }
        });

        (format!("http://{addr}"), seen, join)
    }

    fn tmp_dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("hl_tg_managed_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn qr_renderers_produce_valid_utf8_and_svg() {
        let url = "https://t.me/HaramLite_bot?start=pair_0123456789abcdef0123456789abcdef";
        let term = render_qr_terminal(url).unwrap();
        assert!(term.contains('█') || term.contains('▀') || term.contains('▄'));
        assert!(term.lines().count() >= 10);

        let svg = render_qr_svg(url).unwrap();
        assert!(svg.starts_with("<svg "));
        assert!(svg.contains("viewBox=\"0 0 "));
        assert!(svg.contains("<path fill=\"#111111\" d=\"M"));
        assert!(!svg.contains("<script"));
    }

    #[test]
    fn pairing_saves_settings_atomically_before_sending_ack() {
        let dir = tmp_dir("pair_ack_order");
        let dir_check = dir.clone();
        let saw_saved_before_ack = Arc::new(Mutex::new(false));
        let saw_flag = saw_saved_before_ack.clone();

        let (base_url, seen, join) = spawn_mock_broker(3, move |path, auth, _body| {
            match path {
            "/tg/pair/start" => (
                200,
                vec![],
                r#"{"nonce":"0123456789abcdef0123456789abcdef","secret":"sec_123","qr_url":"https://t.me/HaramLite_bot?start=pair_0123456789abcdef0123456789abcdef","expires_in":300}"#.into(),
            ),
            "/tg/pair/poll" => {
                assert_eq!(auth, Some("Bearer sec_123"));
                (
                    200,
                    vec![],
                    r#"{"status":"delivered","bot_token":"555:AA_BOT","bot_user_id":88001,"owner_user_id":7001,"rotate_token":"rot_initial"}"#.into(),
                )
            }
            "/tg/pair/ack" => {
                assert_eq!(auth, Some("Bearer sec_123"));
                // Verify settings.json already persisted on disk BEFORE /tg/pair/ack is received!
                let loaded = settings::load(&dir_check);
                *saw_flag.lock().unwrap() =
                    loaded.telegram_managed && loaded.telegram_token == "555:AA_BOT" && loaded.telegram_rotate_token == "rot_initial";
                (200, vec![], r#"{"ok":true}"#.into())
            }
            _ => (404, vec![], r#"{"error":"not_found"}"#.into()),
        }
        });

        let started = start_managed_pairing(&base_url).unwrap();
        let polled = poll_managed_pairing(&base_url, &started.nonce, &started.secret).unwrap();
        let payload = match polled {
            PollOutcome::Delivered(p) => p,
            other => panic!("expected Delivered, got {other:?}"),
        };
        let saved =
            save_paired_bot_and_ack(&dir, &base_url, &started.nonce, &started.secret, &payload)
                .unwrap();
        join.join().unwrap();

        assert!(*saw_saved_before_ack.lock().unwrap());
        assert!(saved.telegram_enabled);
        assert!(saved.telegram_managed);
        assert_eq!(saved.telegram_user_id, "7001");
        assert_eq!(saved.telegram_managed_bot_id, "88001");
        let reqs = seen.lock().unwrap();
        assert_eq!(reqs.len(), 3);
        assert_eq!(reqs[0].path, "/tg/pair/start");
        assert_eq!(reqs[1].path, "/tg/pair/poll");
        assert_eq!(reqs[1].auth.as_deref(), Some("Bearer sec_123"));
        assert!(reqs[1].body.contains("0123456789abcdef0123456789abcdef"));
        assert_eq!(reqs[2].path, "/tg/pair/ack");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rotation_saves_before_ack_and_parses_409_429_401() {
        let dir = tmp_dir("rotate_ack_order");
        settings::save(
            &dir,
            &Settings {
                telegram_enabled: true,
                telegram_token: "555:OLD".into(),
                telegram_user_id: "7001".into(),
                telegram_managed: true,
                telegram_managed_bot_id: "88002".into(),
                telegram_rotate_token: "rot_1".into(),
                ..Default::default()
            },
        )
        .unwrap();

        let dir_check = dir.clone();
        let saved_before_ack = Arc::new(Mutex::new(false));
        let flag = saved_before_ack.clone();

        let (base_url, seen, join) =
            spawn_mock_broker(5, move |path, auth, body| match (path, auth) {
                ("/tg/token/replace", Some("Bearer rot_1")) => {
                    assert!(body.contains("88002"));
                    (
                        200,
                        vec![],
                        r#"{"bot_token":"555:NEW","rotate_token":"rot_2"}"#.into(),
                    )
                }
                ("/tg/token/ack", Some("Bearer rot_2")) => {
                    let loaded = settings::load(&dir_check);
                    *flag.lock().unwrap() = loaded.telegram_token == "555:NEW"
                        && loaded.telegram_rotate_token == "rot_2";
                    (200, vec![], r#"{"ok":true}"#.into())
                }
                ("/tg/token/replace", Some("Bearer rot_conflict")) => (
                    409,
                    vec![("Retry-After".into(), "19".into())],
                    r#"{"error":"rotation_in_flight"}"#.into(),
                ),
                ("/tg/token/replace", Some("Bearer rot_cool")) => (
                    429,
                    vec![("Retry-After".into(), "45".into())],
                    r#"{"error":"cooldown_active"}"#.into(),
                ),
                ("/tg/token/replace", Some("Bearer rot_bad")) => {
                    (401, vec![], r#"{"error":"unauthorized"}"#.into())
                }
                _ => (404, vec![], r#"{"error":"not_found"}"#.into()),
            });

        let updated = rotate_managed_bot_and_ack(&dir, &base_url).unwrap();
        assert_eq!(updated.telegram_token, "555:NEW");
        assert_eq!(updated.telegram_rotate_token, "rot_2");
        assert!(*saved_before_ack.lock().unwrap());

        assert_eq!(
            replace_managed_token(&base_url, 88002, "rot_conflict").unwrap(),
            RotateOutcome::InFlight { retry_after: 19 }
        );
        assert_eq!(
            replace_managed_token(&base_url, 88002, "rot_cool").unwrap(),
            RotateOutcome::Cooldown { retry_after: 45 }
        );
        assert_eq!(
            replace_managed_token(&base_url, 88002, "rot_bad").unwrap(),
            RotateOutcome::Unauthorized
        );

        join.join().unwrap();
        let reqs = seen.lock().unwrap();
        assert_eq!(reqs.len(), 5);
        assert_eq!(reqs[0].path, "/tg/token/replace");
        assert_eq!(reqs[1].path, "/tg/token/ack");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn try_rotate_returns_retry_later_on_409_and_429() {
        let dir = tmp_dir("try_rotate_retry_later");
        settings::save(
            &dir,
            &Settings {
                telegram_managed: true,
                telegram_managed_bot_id: "88009".into(),
                telegram_rotate_token: "rot_busy".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let (base_url, _seen, join) = spawn_mock_broker(2, |path, _auth, _body| match path {
            "/tg/token/replace" => (
                429,
                vec![("Retry-After".into(), "12".into())],
                r#"{"error":"cooldown_active"}"#.into(),
            ),
            _ => (404, vec![], "{}".into()),
        });

        let a1 = try_rotate_managed_bot_and_ack(&dir, &base_url);
        assert!(matches!(
            a1,
            RotateAttempt::RetryLater {
                retry_after: 12,
                ..
            }
        ));
        let a2 = try_rotate_managed_bot_and_ack(&dir, &base_url);
        assert!(matches!(
            a2,
            RotateAttempt::RetryLater {
                retry_after: 12,
                ..
            }
        ));
        join.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn redact_secrets_strips_rotate_tokens_and_secrets() {
        let msg = redact_secrets(
            &["super_secret_123", "rot_456"],
            "post failed with super_secret_123 and rot_456".into(),
        );
        assert!(!msg.contains("super_secret_123"));
        assert!(!msg.contains("rot_456"));
        assert!(msg.contains("<محجوب>"));
    }

    #[test]
    fn http_timeout_is_25s_and_broker_maps_404_429_502_and_transport_to_retry_later() {
        assert_eq!(HTTP_TIMEOUT, Duration::from_secs(25));

        let (base_url, _seen, join) = spawn_mock_broker(3, |path, _auth, _body| match path {
            "/tg/pair/poll" => (404, vec![], r#"{"error":"not_found"}"#.into()),
            "/tg/token/replace" => (
                502,
                vec![("Retry-After".into(), "7".into())],
                r#"{"error":"bad_gateway"}"#.into(),
            ),
            _ => (410, vec![], r#"{"error":"gone"}"#.into()),
        });

        // /tg/pair/poll 404 -> Expired (same as 410)
        assert_eq!(
            poll_managed_pairing(&base_url, "nonce_404", "sec").unwrap(),
            PollOutcome::Expired
        );
        assert_eq!(
            poll_managed_pairing(&base_url, "nonce_410", "sec").unwrap(),
            PollOutcome::Expired
        );

        // /tg/token/replace 502 -> Transient -> RetryLater
        assert!(matches!(
            replace_managed_token(&base_url, 88002, "rot_502").unwrap(),
            RotateOutcome::Transient { retry_after: 7, .. }
        ));
        join.join().unwrap();

        // /tg/pair/poll 429 -> RetryLater { retry_after }
        let (base_429, _seen2, join2) = spawn_mock_broker(1, |_path, _auth, _body| {
            (
                429,
                vec![("Retry-After".into(), "11".into())],
                r#"{"error":"rate_limited"}"#.into(),
            )
        });
        assert_eq!(
            poll_managed_pairing(&base_429, "nonce_429", "sec").unwrap(),
            PollOutcome::RetryLater { retry_after: 11 }
        );
        join2.join().unwrap();

        // Transport error -> RetryOutcome::Transient -> RotateAttempt::RetryLater
        let dead = "http://127.0.0.1:1";
        assert!(matches!(
            replace_managed_token(dead, 88002, "rot_dead").unwrap(),
            RotateOutcome::Transient {
                retry_after: 15,
                ..
            }
        ));

        let dir = tmp_dir("rotate_502_retry_later");
        settings::save(
            &dir,
            &Settings {
                telegram_managed: true,
                telegram_managed_bot_id: "88002".into(),
                telegram_rotate_token: "rot_502".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let (base_502, _seen3, join3) = spawn_mock_broker(1, |_path, _auth, _body| {
            (502, vec![], r#"{"error":"bad_gateway"}"#.into())
        });
        let attempt = try_rotate_managed_bot_and_ack(&dir, &base_502);
        join3.join().unwrap();
        assert!(matches!(
            attempt,
            RotateAttempt::RetryLater {
                retry_after: 15,
                ..
            }
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cancel_during_pair_start_prevents_stale_session_storage() {
        let gen = begin_pair_generation();
        clear_active_pair_session();
        assert!(!set_active_pair_session_if_current(
            gen,
            "nonce_stale".into(),
            "secret_stale".into()
        ));
        assert_eq!(get_active_pair_session(), None);

        let fresh_gen = begin_pair_generation();
        assert!(set_active_pair_session_if_current(
            fresh_gen,
            "nonce_fresh".into(),
            "secret_fresh".into()
        ));
        assert_eq!(
            get_active_pair_session(),
            Some(("nonce_fresh".into(), "secret_fresh".into()))
        );
        clear_active_pair_session();
    }

    #[test]
    fn broker_url_requires_https_except_loopback_and_validates_payload_and_expires() {
        assert_eq!(
            validate_broker_url("https://tg.haramlite.com/").unwrap(),
            "https://tg.haramlite.com"
        );
        assert_eq!(
            validate_broker_url("http://127.0.0.1:8787/").unwrap(),
            "http://127.0.0.1:8787"
        );
        assert_eq!(
            validate_broker_url("http://localhost:8787").unwrap(),
            "http://localhost:8787"
        );
        assert_eq!(
            validate_broker_url("http://[::1]:8787").unwrap(),
            "http://[::1]:8787"
        );
        for bad in [
            "http://tg.haramlite.com",
            "http://127.evil.com",
            "https://user:pass@tg.haramlite.com",
            "ftp://tg.haramlite.com",
            "https://tg.haramlite.com\\evil",
            "",
        ] {
            assert!(
                validate_broker_url(bad).is_err(),
                "broker URL must be rejected: {bad}"
            );
        }

        let bad_expires_low = PairStart {
            nonce: "n1".into(),
            secret: "s1".into(),
            qr_url: "https://t.me/bot?start=pair_1".into(),
            expires_in: 10,
        };
        assert!(validate_pair_start(&bad_expires_low).is_err());

        let bad_expires_high = PairStart {
            expires_in: u64::MAX,
            ..bad_expires_low.clone()
        };
        assert!(validate_pair_start(&bad_expires_high).is_err());

        let bad_payload = PairedPayload {
            bot_token: "not-a-token".into(),
            bot_user_id: 1,
            owner_user_id: 2,
            rotate_token: "rot_ok".into(),
        };
        assert!(validate_paired_payload(&bad_payload).is_err());
        let bad_id = PairedPayload {
            bot_token: "123:ABC".into(),
            bot_user_id: 0,
            owner_user_id: 2,
            rotate_token: "rot_ok".into(),
        };
        assert!(validate_paired_payload(&bad_id).is_err());
    }

    #[test]
    fn debug_impl_never_leaks_tokens_or_api_hash() {
        let start = PairStart {
            nonce: "nonce_public".into(),
            secret: "SECRET_PAIR_TOKEN_999".into(),
            qr_url: "https://t.me/bot?start=pair_1".into(),
            expires_in: 300,
        };
        let d_start = format!("{start:?}");
        assert!(!d_start.contains("SECRET_PAIR_TOKEN_999"), "{d_start}");
        assert!(d_start.contains(REDACTED), "{d_start}");

        let paired = PairedPayload {
            bot_token: "123456:BOT_SECRET_AAA".into(),
            bot_user_id: 123456,
            owner_user_id: 777,
            rotate_token: "ROTATE_SECRET_BBB".into(),
        };
        let d_paired = format!("{paired:?}");
        assert!(!d_paired.contains("BOT_SECRET_AAA"), "{d_paired}");
        assert!(!d_paired.contains("ROTATE_SECRET_BBB"), "{d_paired}");
        assert!(d_paired.contains(REDACTED), "{d_paired}");

        let rot = RotatedTokens {
            bot_token: "123456:BOT_SECRET_CCC".into(),
            rotate_token: "ROTATE_SECRET_DDD".into(),
        };
        let d_rot = format!("{rot:?}");
        assert!(!d_rot.contains("BOT_SECRET_CCC"), "{d_rot}");
        assert!(!d_rot.contains("ROTATE_SECRET_DDD"), "{d_rot}");

        let cfg = crate::telegram::TgConfig {
            token: "999999:TG_CFG_SECRET_EEE".into(),
            owner_id: Some(777),
            audio_only: false,
            local_url: None,
            group_mode: crate::telegram::GroupMode::Mentions,
            managed: true,
        };
        let d_cfg = format!("{cfg:?}");
        assert!(!d_cfg.contains("TG_CFG_SECRET_EEE"), "{d_cfg}");
        assert!(d_cfg.contains(REDACTED), "{d_cfg}");

        let s = Settings {
            telegram_token: "888888:SETTINGS_TOKEN_FFF".into(),
            telegram_api_hash: "API_HASH_SECRET_GGG".into(),
            telegram_rotate_token: "ROTATE_SETTINGS_HHH".into(),
            ..Default::default()
        };
        let d_s = format!("{s:?}");
        assert!(!d_s.contains("SETTINGS_TOKEN_FFF"), "{d_s}");
        assert!(!d_s.contains("API_HASH_SECRET_GGG"), "{d_s}");
        assert!(!d_s.contains("ROTATE_SETTINGS_HHH"), "{d_s}");
        assert!(d_s.contains(REDACTED), "{d_s}");
    }
}

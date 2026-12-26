//! Sprint T1 — Telegram bot bridge (settings-driven, off by default).
//!
//! Split into focused submodules under `telegram/` with zero behavior change:
//! - `api.rs`: HTTP calls, multipart upload, media sending, ephemeral messages
//! - `security.rs`: OTP pairing, local URL SSRF gate, access allow-list, path confinement
//! - `queue.rs`: group send pacing, send queue writer, job queue/FIFO slots, status write gate
//! - `state.rs`: runtime state, pending/oversize/approval stores, job rows, settings application
//! - `i18n.rs`: bot languages, translations, commands formatting, progress bars
//! - `identity.rs`: bot commands registration, bot name/photo identity, stats helpers
//! - `jobs.rs`: incoming parsing, update/job dispatch, polling, media sending, oversize handling

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::pipeline::{Mode, OutFormat, OutKind};
use crate::settings::Settings;
use crate::slots;

mod api;
mod i18n;
mod identity;
mod jobs;
mod queue;
mod security;
mod state;
#[cfg(test)]
mod tests;

#[cfg(test)]
pub(super) use api::ttl_ms_test_override;
pub use api::NotifyPath;
use api::*;
use i18n::*;
pub use i18n::{status_text, Lang};
use identity::*;
pub use identity::{apply_bot_commands, set_identity_now, sync_bot_identity, BotSetupError};
pub use jobs::Source;
use jobs::*;
use queue::*;
use security::*;
pub use security::{
    confine_file_path, normalize_local_url, pairing_code, telegram_local_url_gate, ConfinedPath,
    LocalUrlGate,
};
use state::*;
pub use state::{apply_settings, init, notify_limit_changed, set_commands_now, status_json};

// ── caps (core.telegram.org/bots/api) ───────────────────────────────────────
/// Hard cloud cap on anything a bot sends.
pub const CLOUD_SEND_MAX_BYTES: u64 = 50 * 1024 * 1024;
/// Hard cloud cap on what a bot may download from a user's message.
pub const CLOUD_DOWNLOAD_MAX_BYTES: u64 = 20 * 1024 * 1024;
/// We aim well under `CLOUD_SEND_MAX_BYTES`: the container adds overhead and a
/// rejected upload is worse than a slightly smaller file.
pub const CLOUD_TARGET_MB: f64 = 40.0;
/// حدّ أعلى **صريح** لعدد الملفات المعلَّقة في المحادثة الواحدة (بانتظار اختيار
/// الوضع). بدونه ينمو السِجلّ بلا سقف، ومع بلوغه يُقال للمستخدم صراحةً
/// «أكمل الملفات الحالية أولاً» — لا إسقاط صامت ولا نموّ أبدي.
pub const MAX_PENDING_PER_CHAT: usize = 10;
/// صلاحية سؤال تجاوز السقف: بعده لا يُنفَّذ ضغطٌ قديم (ضغطة على سؤال منسيّ
/// تُجاب بصراحة)، **والناتج يبقى في مجلد النتائج** — لا حذف (شرط قبول م٣).
pub const OVERSIZE_TTL: Duration = Duration::from_secs(30 * 60);
/// Video-bitrate floor under which the picture is not worth sending.
pub use crate::media::MIN_WATCHABLE_VIDEO_KBPS;
const AUDIO_KBPS: u32 = 96;
const LONG_POLL_SECS: u64 = 25;
/// Telegram tolerates roughly one edit/second per chat; edits are cosmetic, so
/// they are throttled hard to leave room for real API calls.
const EDIT_MIN_GAP: Duration = Duration::from_secs(3);
/// Local Bot API server default port (telegram-bot-api).
pub const LOCAL_SERVER_HINT: &str = "http://127.0.0.1:8081";
/// كم ينتظر `/kill` قبل أن يجيب (م٢): الانتظار **محدود**، وبعد انتهائه يقول
/// الحقيقة («طُلب الإلغاء…») بدل وعد لا يُضمن.
///
/// **وقُصِّر من ٢٠ ث إلى ٢ ث (م٢/إصلاح)**: هذا الانتظار يقع على **خيط تحديثات
/// البوت**، فكل `/kill` كان **يحجب كل أوامر المحادثة** حتى ٢٠ ث — وأوامر أخرى
/// (‏`/status` · `/kill` ثانٍ) لا تُقرأ إلا بعدها. والمهلة القصيرة تكفي للحالة
/// الغالبة (العمليات المنفصلة تُقتل في أجزاء الثانية)، وإن كانت المهمّة داخل
/// نداء المحرّك فالجواب الصادق يصل فوراً بدل انتظارٍ لا يغيّر شيئاً (النداء
/// غير قابل للقطع أصلاً).
pub const CANCEL_CONFIRM_WAIT: Duration = Duration::from_secs(2);
/// الحدّ المعلَن للمستخدم لسقوط المهمّة بعد طلب الإلغاء وهي داخل نداء المحرّك
/// (ONNX غير قابل للقطع داخل العملية) — **مشتقّ من المقيس لا مكتوب بيد**:
/// [`crate::pipeline::ENGINE_CALL_CEILING_SECS`] هو الرقم الواحد الذي تقرؤه
/// الواجهة أيضاً، وحارس تكافؤ يمنع تباعدهما (`src/__tests__/stopCeiling.parity.test.ts`).
///
/// **وسابقة مُصلَحة**: كان هنا `150` وفي الواجهة `141` — **رقمان مختلفان لنفس
/// الحالة**، وكلاهما من عيّنة ١٤٠ ث قديمة أقلّ من أطول ما قيس بأكثر من ثلاث
/// مرات. فالثابت الآن واحد، والصياغة تقول «أطول ما قيس» لا «≤ كذا ث».
pub const INFERENCE_BAIL_HINT_SECS: u64 = crate::pipeline::ENGINE_CALL_CEILING_SECS;
/// **النصّ النهائي الواحد للإلغاء** — تُستعمله المواضع الثلاثة: جواب الزرّ،
/// وجواب `/kill`، والتعديل النهائي لرسالة الحالة. فواحدٌ لا ثلاثة، والشاشة
/// تقول الشيء نفسه حيث نظر المستخدم.
pub(crate) const CANCELLED_TEXT: &str = "🛑 أُلغيت";
/// **أطول زمن مقيس لإلغاء مهمّة في مرحلة التحضير** (تنزيل رابط أو استلام ملف)
/// — أجزاء من الثانية لا دقائق، لأن أدوات التحضير (yt-dlp/ffmpeg) عمليات فرعية
/// **مسجَّلة في سياق المهمّة وموضوعة في مهمّة نواة** فيقتلها `cancel_job` مع
/// شجرتها كاملة (`proc::kill_children`).
///
/// ## من أين جاء الرقم — قياس حيّ على الأداة الحقيقية (م٣/إصلاح٢)
///
/// **القياس**: `yt-dlp` الحقيقي (‏`bin/yt-dlp.exe` بعمليّتين: مُشغّل + عامل)،
/// تنزيل حقيقي من يوتيوب، ثم إلغاء من السِجلّ (`slots::cancel_job` — نفس مسار
/// زرّ تلغرام و`/kill`) فور أول سطر تقدّم:
/// **٢٢٧ · ٢١٦ · ٢١٨ · ٢١٨ مللي** في أربعة تشغيلات ⇒ **أطول ما قيس ٢٢٧ مللي**،
/// وصار الرقم المعلن **٠.٣ ث** (تقريب لأعلى إلى عُشر). والحارس المعزول
/// `yt_dlp::tests::live_cancel_during_a_real_download_measures_the_true_kill_time`
/// يعيد هذا القياس، **وجردُه في كل تشغيل: عمليّتا yt-dlp قبل الإلغاء ⇒ صفر
/// بعدهما**.
///
/// ## و**الرقم السابق (٣.٦ ث) كان مبنيّاً على إسناد سبب خاطئ**
///
/// قِيس في م٣ أنه كان **خروج yt-dlp نفسه بخطأ شبكة** (‏`exit code: 1`) لا
/// قتلاً — أي قياسٌ صحيح بآلية مفهومة خطأً. فأُبطل الرقم، وهذا بديله مقيساً.
///
/// ## ولا يُخفَّض ولا يُرفع بلا قياس
///
/// حارس `the_prepare_phase_cancel_reply_carries_a_measured_number` يقيس الإلغاء
/// **من مسار التنزيل الإنتاجي نفسه** (`download_media` بثنائي مزيّف نائم — لا
/// بديل يشبهه) ويسقط إن تجاوز الرقم، ويسقط إن خرج الرقم من نطاق «القتل الفوري»
/// (‏< ١ ث) فيصير سقفاً مطّاطاً بلا قياس.
pub const CANCEL_PREPARE_WORST_SECS: f64 = 0.3;

// ── م٤: المجموعات — الحدود المقيسة من توثيق تلغرام نفسه ─────────────────────
/// سقف الإرسال في المجموعة (‏core.telegram.org/bots/faq): **≈٢٠ رسالة/دقيقة**،
/// و**≈رسالة/ثانية** للمحادثة الواحدة. الرقمان مكتوبان هنا صراحةً ليُقرآ من
/// الشيفرة لا من نيّة، ويُفرَضان على **كل** إرسال وتعديل في محادثة معرّفها سالب
/// (مجموعة) عبر [`SendPacer`] — وتعديلات التقدّم تمرّ أصلاً ببوّابة الرسالة
/// ([`status_push`]) فلا خيط يكتب بلا حدّ.
pub const GROUP_MSG_PER_MINUTE: usize = 20;
/// أدنى فرق بين رسالتين في المحادثة نفسها.
pub const GROUP_MIN_GAP: Duration = Duration::from_secs(1);

/// حدود `setMyCommands` في Bot API: **١٠٠ أمر** كحدّ أقصى · اسم الأمر **١–٣٢**
/// (إنجليزي صغير/أرقام/`_`) · وصفه **١–٢٥٦**. تُفحَص على [`COMMANDS`] نفسها في
/// اختبار — فحدُّ الـAPI ليس نيّةً في تعليق.
pub const MAX_BOT_COMMANDS: usize = 100;
pub const MAX_COMMAND_NAME: usize = 32;
pub const MAX_COMMAND_DESC: usize = 256;

// ── م٥: هوية البوت (الاسم والصورة) ──────────────────────────────────────────

/// الاسم الذي يُطبَّق عند تفعيل «استخدم اسم HaramLite وصورته للبوت».
pub const BOT_DISPLAY_NAME: &str = "HaramLite";

/// حدّ `setMyName`: **٠–٦٤ حرفاً**، والفراغ **يزيل** الاسم المخصّص لتلك اللغة
/// ولا يُرجع الافتراضي — فلذلك يُخزَّن السابق صراحةً قبل أي تبديل.
pub const MAX_BOT_NAME: usize = 64;

/// **شكلان للرسالة الفانية لا شكل واحد**:
/// * 10.2 (١٤ يوليو ٢٠٢٦): `receiver_user_id` **مسطّحاً**؛
/// * 10.3 (٢٤ أغسطس ٢٠٢٦): **استُبدل** بكائن `ephemeral_message_parameters`
///   (نصّ سجلّ التغييرات: «replaced the parameters receiver_user_id … with the
///   parameter ephemeral_message_parameters»).
///
/// فلا يُثبَّت شكل في الشيفرة: يُجرَّب الأحدث ثم الأقدم، و**لا يُبنى عليه سلوك**
/// أصلاً — التسليم **غير مضمون** (لا يصل غير المتّصلين)، والردّ على رسالة فانية
/// يجب أن يقع خلال ١٥ ث. فالأساس هو [`notify_member`] وسقوطُه إلى **الخاص** ثم
/// إلى المحادثة نفسها، والفانية تحسينٌ لا عماد (شرط ت٨).
pub const EPHEMERAL_PARAMS_V10_3: &str = "ephemeral_message_parameters";
pub const EPHEMERAL_PARAMS_V10_2: &str = "receiver_user_id";

/// م٤: كيف يُخاطَب البوت في **المجموعة**. وضعان لا أكثر، والمجهول يُقيَّد في
/// `settings::clamp_group_mode` قبل أن يصل إلى هنا.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GroupMode {
    /// **الافتراضيّ (قرار المالك)**: لا معالجة إلا لما خُوطب فيه البوت
    /// (منشن أو ردّ على رسالته). وما عدا ذلك **صمت** — ليس تجاهلاً، بل لأن
    /// رسالةً لا تخاطبه ليست طلباً.
    #[default]
    Mentions,
    /// الموسَّع: كل رسالة تُعرَض على **المالك في خاصّه** كبطاقة أزرار، ولا
    /// معالجة قبل ضغطته — فالموافقة تحلّ محلّ المنشن.
    All,
}

/// نوع المحادثة كما يعنينا: **خاصة** (المالك وحده) أو **مجموعة** (فيها غير
/// المالك، فتلزم قائمة السماح والأوضاع).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatKind {
    Private,
    Group,
}

/// هوية البوت من `getMe` — بها وحدها يُعرَف المنشن (`@username`) والردّ على
/// رسالة البوت. وبلا معرفةٍ لا تُدَّعى معرفة: [`PollState::identity`] يبقى
/// فارغاً و`mentions_bot` تعيد `false` بصدق.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BotIdentity {
    pub id: i64,
    pub username: String,
}

impl BotIdentity {
    fn known(&self) -> bool {
        self.id != 0 || !self.username.is_empty()
    }
}

/// The settings that actually change behaviour — compared on every
/// `set_settings` so the worker is only restarted when something moved.
#[derive(Clone, PartialEq, Eq)]
pub struct TgConfig {
    pub token: String,
    pub owner_id: Option<i64>,
    pub audio_only: bool,
    pub local_url: Option<String>,
    /// م٤: وضع المجموعة (يُقرأ من الإعدادات ويدخل مقارنة إعادة التشغيل —
    /// تغييره يجب أن يبني عاملاً جديداً لا أن يبقى القديم).
    pub group_mode: GroupMode,
    /// البند 10 (0.3.2): بوت مُدار عبر وسيط `tg.haramlite.com` (يُفعّل قاطع الدائرة عند 401).
    pub managed: bool,
}

impl std::fmt::Debug for TgConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let masked_token = if self.token.is_empty() {
            ""
        } else {
            crate::tg_managed::REDACTED
        };
        f.debug_struct("TgConfig")
            .field("token", &masked_token)
            .field("owner_id", &self.owner_id)
            .field("audio_only", &self.audio_only)
            .field("local_url", &self.local_url)
            .field("group_mode", &self.group_mode)
            .field("managed", &self.managed)
            .finish()
    }
}

impl TgConfig {
    pub fn from_settings(s: &Settings) -> Self {
        let trim = |v: &str| v.trim().to_string();
        let token = trim(&s.telegram_token);
        let owner = trim(&s.telegram_user_id);
        let local = trim(&s.telegram_local_url);
        Self {
            token,
            owner_id: owner.parse::<i64>().ok(),
            audio_only: s.telegram_audio_only,
            // A URL without a scheme is what people actually type — and the
            // normalization is `normalize_local_url` alone (ج2: المصدر الواحد
            // للبوابة والـconfig، فلا يُحكَم على نصٍّ ويُبنى آخر).
            local_url: {
                let normalized = normalize_local_url(&local);
                if normalized.is_empty() {
                    None
                } else if matches!(
                    telegram_local_url_gate(&local, true),
                    LocalUrlGate::Allow { .. }
                ) {
                    Some(normalized)
                } else {
                    tracing::warn!(
                        target: "telegram",
                        "تجاهل telegram_local_url غير صالح أثناء تحميل الإعدادات"
                    );
                    None
                }
            },
            group_mode: if crate::settings::clamp_group_mode(&s.telegram_group_mode)
                == crate::settings::GROUP_MODE_ALL
            {
                GroupMode::All
            } else {
                GroupMode::Mentions
            },
            managed: s.telegram_managed,
        }
    }

    /// A bot cannot run without a token; everything else has a safe default.
    pub fn usable(&self) -> bool {
        !self.token.is_empty()
    }

    /// Pairing gate: with no owner id configured, NOBODY is processed — not
    /// even an educated guess. The bot answers with the caller's id so the
    /// owner can paste it into the settings.
    pub fn allows(&self, from_id: i64) -> bool {
        matches!(self.owner_id, Some(o) if o == from_id)
    }

    pub fn is_local(&self) -> bool {
        self.local_url.is_some()
    }

    /// Bot API root for both the cloud and a local server — the only
    /// difference between the two transports.
    fn api(&self) -> String {
        let base = self
            .local_url
            .clone()
            .unwrap_or_else(|| "https://api.telegram.org".to_string());
        format!("{base}/bot{}", self.token)
    }
}

// ── delivery policy (pure — unit-tested, no network) ────────────────────────

/// What to do with a finished result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    /// Send the produced video untouched (it already fits, or we are local).
    Video,
    /// Re-encode at `target_kbps` so it fits the cloud cap.
    VideoShrunk { target_kbps: u32 },
    /// Send the audio track only — the owner asked, or no watchable picture
    /// can fit into the cap at this duration.
    Audio,
}

/// Pre-flight, before spending minutes on a video render: at this duration can
/// a cloud upload ever carry a watchable picture? Local server ⇒ always yes.
pub fn video_worth_rendering(duration_secs: f64, local: bool) -> bool {
    if local || crate::media::invalid_budget(duration_secs) {
        return true;
    }
    crate::media::target_video_kbps(duration_secs, CLOUD_TARGET_MB, AUDIO_KBPS)
        >= MIN_WATCHABLE_VIDEO_KBPS
}

/// Post-flight: the real produced size is known, so only shrink when needed.
pub fn plan_delivery(
    produced_bytes: u64,
    duration_secs: f64,
    has_video: bool,
    audio_only: bool,
    local: bool,
) -> Delivery {
    if !has_video || audio_only {
        return Delivery::Audio;
    }
    if local {
        return Delivery::Video;
    }
    if produced_bytes > 0 && produced_bytes <= (CLOUD_TARGET_MB * 1024.0 * 1024.0) as u64 {
        return Delivery::Video;
    }
    let kbps = crate::media::target_video_kbps(duration_secs, CLOUD_TARGET_MB, AUDIO_KBPS);
    if kbps < MIN_WATCHABLE_VIDEO_KBPS {
        Delivery::Audio
    } else {
        Delivery::VideoShrunk { target_kbps: kbps }
    }
}

/// Standard Telegram "/start"-style payload parsing.
fn parse_mode_action(data: &str) -> Option<(String, Mode)> {
    let mut it = data.splitn(3, ':');
    if it.next()? != "mode" {
        return None;
    }
    let mode = match it.next()? {
        "song" => Mode::Song,
        "clip" => Mode::Clip,
        _ => return None,
    };
    let token = it.next()?.to_string();
    if token.is_empty() {
        return None;
    }
    Some((token, mode))
}

/// وسم مهمّة البوت في سِجلّ المهامّ (م٢): `telegram:<chat_id>:<user_id>`.
///
/// **لماذا الوسم لا معرّف المهمّة وحده**: `/kill` يجب أن يُلغي مهمّة **مَن
/// أرسلها** لا مهمّة غيره. والوسم هو ما يجعل المهمّة قابلة للعثور عليها من
/// الخيط الذي يعالج التحديث، بلا حالة إضافية تُزامَن.
///
/// **ولماذا `<user_id>` أُضيف في م٤**: مجموعةٌ فيها عشرة أعضاء كلّهم بوسم
/// `telegram:<chat>` واحد تعني أن `/kill` واحداً — أو ضغطة زرّ — تُلغي مهامّ
/// **الجميع**. والفصل بالمستخدم هو ما يجعل «لا يُلغي أحدٌ مهمّة غيره» صحيحاً
/// بالبناء لا بالوعد.
fn job_label(chat_id: i64, user_id: i64) -> String {
    format!("telegram:{chat_id}:{user_id}")
}

/// بادئة مهامّ محادثةٍ بعينها — كل مستخدميها. تُقرأ بها `/status` (للمالك).
fn chat_label_prefix(chat_id: i64) -> String {
    format!("telegram:{chat_id}:")
}

/// هل هذه المحادثة مجموعة؟ تلغرام يعطي المجموعات والقنوات معرّفات **سالية**،
/// والمعرّف الموجب محادثة خاصة. الشرط واحد في كل الملف.
fn is_group_chat(chat_id: i64) -> bool {
    chat_id < 0
}

/// نوع المحادثة من التحديث: `chat.type` إن وُجد، وإلا فالإشارة الرقمية —
/// فاختبارٌ يبني مجموعةً بمعرّف سالب بلا حقل نوع لا يُقرأ خاصاً.
fn chat_kind_of(chat_id: i64, msg: &Value) -> ChatKind {
    match msg.pointer("/chat/type").and_then(Value::as_str) {
        Some("private") => ChatKind::Private,
        Some("group" | "supergroup" | "channel") => ChatKind::Group,
        _ if is_group_chat(chat_id) => ChatKind::Group,
        _ => ChatKind::Private,
    }
}

/// معرّفات المهامّ النشطة **لهذا المستخدم في هذه المحادثة** (وسم
/// `telegram:<chat_id>:<user_id>`).
fn active_job_ids(chat_id: i64, user_id: i64) -> Vec<u64> {
    let want = job_label(chat_id, user_id);
    slots::active_jobs()
        .into_iter()
        .filter(|j| j.label == want)
        .map(|j| j.id)
        .collect()
}

/// معرّفات مهامّ **المحادثة كلها** — كل مستخدميها. يقرؤها `/kill` من المالك
/// وحده (و`/status`)، ولا يقرؤها زرٌّ ولا أمرُ عضو.
fn active_job_ids_in_chat(chat_id: i64) -> Vec<u64> {
    let prefix = chat_label_prefix(chat_id);
    slots::active_jobs()
        .into_iter()
        .filter(|j| j.label.starts_with(&prefix))
        .map(|j| j.id)
        .collect()
}

/// زر الإلغاء على رسالة التقدّم: `cancel:<chat_id>:<user_id>` — نفس معنى
/// `/kill` حرفاً، **وموثَّقٌ بصاحبه**: ضغطة من غيره تُرفض قبل أن تصل إلى السِجلّ.
fn cancel_button(chat_id: i64, user_id: i64) -> Value {
    json!({
        "inline_keyboard": [[
            { "text": "🛑 إلغاء", "callback_data": format!("cancel:{chat_id}:{user_id}") }
        ]]
    })
}

/// يقرأ `cancel:<chat_id>:<user_id>`. الشكل القديم `cancel:<chat_id>` بلا صاحب
/// **لا يُقبل**: بلا صاحبٍ لا يمكن مصادقة الضغطة، والقبول يعني إلغاء مهامّ
/// الجميع (وهو الفرق بين ت٢ وت٥).
fn parse_cancel_button(data: &str) -> Option<(i64, i64)> {
    let rest = data.strip_prefix("cancel:")?;
    let mut it = rest.split(':');
    let chat: i64 = it.next()?.trim().parse().ok()?;
    let user: i64 = it.next()?.trim().parse().ok()?;
    if it.next().is_some() {
        return None;
    }
    Some((chat, user))
}

/// **لوحة فارغة صراحةً** — إزالة الأزرار تُطلَب ولا تُترك لسلوك ضمني.
///
/// **عطل ميداني (بلاغ المالك)**: كان زرّ الإلغاء يظهر «لثانية واحدة أو أقل ثم
/// يختفي»؛ والسبب أن تعديل رسالة الحالة لم يكن يمرّر `reply_markup` — وتلغرام
/// يحذف لوحة الأزرار عند تعديلٍ لا لوحة فيه. والعلاج من الطرفين: كل تعديل
/// **يمرّر لوحته صراحةً** (زرّ الإلغاء وهو جارية، وفارغةً عند الانتهاء)، فلا
/// يبقى السلوك معلَّقاً على تفصيلٍ في الـAPI.
fn no_keyboard() -> Value {
    json!({ "inline_keyboard": [] })
}

/// ينفّذ الإلغاء ويعيد **نصّاً صادقاً**: لا يقول «أُلغيت» إلا إذا فرغت المهمّة
/// فعلاً من السِجلّ. و`cancel_job` وحده يعيد «سُجِّل الطلب» لا «توقّف العمل»،
/// والفرق بينهما دقائق ممكنة داخل نداء المحرّك (ONNX غير قابل للقطع).
///
/// `pub(crate)` لأن قياس **زمن الحجب** يحتاج سِجلّ المهامّ الحقيقي، ومرافقه في
/// `slots::tests` حيث يوجد (`registry_lock` + `run_registered`).
///
/// **م٤**: الإلغاء صار **لمستخدمٍ بعينه** (`user_id`) لا لكل مهامّ المحادثة —
/// وهو نصّ «لا يُلغي أحدٌ مهمّة غيره» في مسار `/kill`.
pub(crate) fn cancel_chat_jobs(chat_id: i64, user_id: i64) -> String {
    cancel_chat_jobs_with(chat_id, user_id, CANCEL_CONFIRM_WAIT)
}

/// نفس العمل بمهلة انتظار صريحة — والمنتَج ينادي [`cancel_chat_jobs`] بمهلة
/// [`CANCEL_CONFIRM_WAIT`]، وهذه تُقاس بها **نصوص المراحل** بلا انتظار ثانيتين
/// في كل فحص (والمهلة لا تغيّر النصّ، بل تُغيّر جواب «هل فرغت فعلاً؟»).
///
/// **و`cancel_job` لكل معرّف — لا `cancel_all`** (شرط ت٥): `cancel_all` يوقف
/// كل ما على الجهاز (ومنها مهامّ الواجهة والجسر ومستخدمٍ آخر)، وهو عكس المطلوب.
pub(crate) fn cancel_chat_jobs_with(chat_id: i64, user_id: i64, wait: Duration) -> String {
    cancel_ids(&active_job_ids(chat_id, user_id), wait)
}

/// **`/kill` من المالك**: يوقف مهامّ **المحادثة كلها** — المالك صاحب الجهاز،
/// وأمره يوقف ما يجري في محادثته.
///
/// **وحدُّه**: لا يمسّ محادثةً أخرى ولا مهمّة الواجهة/الجسر/CLI. وهذا فرقُه عن
/// [`slots::cancel_all`] — والأخير يوقف **كل** ما على الجهاز، ومنه عمل
/// المستخدم نفسه في نافذة أخرى (وهو ما يمنعه حارس ت٥).
///
/// **وأما الضغطة على زرّ** فتبقى لصاحب المهمّة أو المالك وحدهم (ت٢)، والأمرُ
/// لا يغيّر ذلك: العضو لا يملك `/kill` أصلاً (ت٧).
pub(crate) fn cancel_chat_all_jobs(chat_id: i64) -> String {
    cancel_ids(&active_job_ids_in_chat(chat_id), CANCEL_CONFIRM_WAIT)
}

/// النواة الواحدة للإلغاء: `cancel_job` لكل معرّف — **لا `cancel_all`**.
fn cancel_ids(ids: &[u64], wait: Duration) -> String {
    if ids.is_empty() {
        return "لا مهمّة جارية".to_string();
    }
    let mut marked = 0;
    for id in ids {
        if slots::cancel_job(*id) {
            marked += 1;
        }
    }
    if marked == 0 {
        return "لا مهمّة جارية".to_string();
    }
    // الانتظار **محدود**: بعد انتهائه نقول الحقيقة لا الوعد. **والمرحلة تُقرأ
    // من السِجلّ** (م٣/إصلاح)، فلا يُقال «بعد انتهاء نداء المحرّك» لمهمّة ما
    // زالت تنزّل: عدد صادق لمرحلةٍ صادقة.
    let gone = slots::wait_until_gone(ids, wait);
    cancel_reply(gone, slots::phase_of(ids))
}

/// الجواب الواحد بعد طلب الإلغاء — دالّة **نقيّة** لتُقاس بلا مهمّة حقيقية،
/// ولئلا يفترق نصّان لنفس الحالة.
///
/// **والنصّ بحسب المرحلة** (م٣/إصلاح): كان نصّاً واحداً يقول دائماً «سيتوقّف بعد
/// انتهاء نداء المحرّك الجاري… أطول ما قيس ٩.٤ دقيقة» — **حتى في مرحلة
/// التنزيل**، والمدقّق قاس الإلغاء هناك **٣.٦ ث** فعلية (قتل `yt-dlp`/`ffmpeg`
/// فوريّ). فالآن:
/// * [`slots::JobPhase::Preparing`] ⇒ الرقم المقيس لتلك المرحلة
///   ([`CANCEL_PREPARE_WORST_SECS`])، ويُقال إن الأدوات تُقتل فوراً (وهو صحيح
///   هناك وحده — لا يُقال عن نداء المحرّك).
/// * [`slots::JobPhase::Processing`] ⇒ الحدّ الصادق لتلك المرحلة:
///   [`INFERENCE_BAIL_HINT_SECS`] لنداء المحرّك الذي لا يُقطع داخل العملية،
///   و[`slots::DEFAULT_WAIT`] لفتحة الجهاز التي قد تنتظرها (والانتظار لا يقرأ
///   رمز الإلغاء، فذكره صدقٌ لا زيادة).
///
/// **ولا يُقال «فوراً»** عن نداء المحرّك (نصيحة المالك): هو نداء واحد داخل
/// العملية لا نقطة إلغاء فيه، فالصياغة تقول **«أطول ما قيس»** وتُصرّح بأنّ
/// الغالب أقلّ بكثير.
pub(crate) fn cancel_reply(gone: bool, phase: slots::JobPhase) -> String {
    if gone {
        return CANCELLED_TEXT.to_string();
    }
    match phase {
        slots::JobPhase::Preparing => format!(
            "🛑 طُلب الإلغاء — المهمّة في مرحلة التحضير (تنزيل/استلام): أدواتها \
             (yt-dlp/ffmpeg) تُقتل فوراً. أطول ما قيس في هذه المرحلة {:.1} ث.",
            CANCEL_PREPARE_WORST_SECS
        ),
        slots::JobPhase::Processing => {
            let secs = INFERENCE_BAIL_HINT_SECS;
            let mins = secs as f64 / 60.0;
            let slot_mins = slots::DEFAULT_WAIT.as_secs() / 60;
            format!(
                "🛑 طُلب الإلغاء — المهمّة في مرحلة المعالجة: إمّا تنتظر فتحة \
                 جهاز (حتى {slot_mins} دقيقة)، وإمّا داخل نداء محرّك لا يُقطع داخل \
                 العملية (لا نقطة إلغاء فيه). أطول ما قيس {mins:.1} دقيقة ({secs} ث)، \
                 والغالب أقلّ بكثير."
            )
        }
    }
}

/// First http(s) URL in a message — the only "link" the bot will chase.
fn find_url(text: &str) -> Option<String> {
    let start = text.find("http://").or_else(|| text.find("https://"))?;
    let rest = &text[start..];
    let end = rest
        .find(|c: char| c.is_whitespace() || c == '"' || c == '<' || c == '>')
        .unwrap_or(rest.len());
    let url = &rest[..end];
    // A bare scheme is not a link.
    if url.len() > 12 {
        Some(url.to_string())
    } else {
        None
    }
}

fn human_mb(bytes: u64) -> String {
    format!("{:.1}MB", bytes as f64 / (1024.0 * 1024.0))
}

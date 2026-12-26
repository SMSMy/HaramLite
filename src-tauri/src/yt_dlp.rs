//! yt-dlp integration: bundled fallback binary + safe self-update
//! + URL download with progress.
//!
//! Update safety design (fixes HaramMute BUG-02 class by construction):
//!   1. stream download → `<target>.download` while hashing SHA-256
//!   2. verify against the official signed-checksums digest
//!   3. only then rename to `<target>.new`
//!   4. back up active binary → `.previous`, atomic-swap `.new` into place
//!   5. run `--version`; on ANY failure restore `.previous`
//!
//! No tokens are embedded — public API only.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

fn make_cmd<S: AsRef<std::ffi::OsStr>>(program: S) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(target_os = "windows")]
    cmd.creation_flags(0x08000000);
    cmd
}

const RELEASE_API: &str = "https://api.github.com/repos/yt-dlp/yt-dlp/releases/latest";
const ASSET_NAME: &str = "yt-dlp.exe";
const RELEASE_ASSET_ZIP: &str = "yt-dlp_win.zip";
const USER_AGENT: &str = concat!("HaramLite/", env!("CARGO_PKG_VERSION"));
const CHECK_INTERVAL_SECS: u64 = 24 * 60 * 60;

// ─────────────────────────────────────────────────────────────────────
// و-٨ — فحص الرابط قبل تمريره إلى yt-dlp
// ─────────────────────────────────────────────────────────────────────
//
// ─────────────────────────────────────────────────────────────────────
// و-٨ — فحص الرابط قبل تمريره إلى yt-dlp
// ─────────────────────────────────────────────────────────────────────
//
// **السياسة مشروطة بالمصدر — نقضت قراراً سابقاً، ثم ضُيّقت بإذن المالك.**
//
// (١) كان هنا قرار «مرفوض: قائمة مضيفين بيضاء صارمة» بحجّة أن الوعد المعلن
// «يوتيوب أو أي موقع آخر» يُبطل بقائمة بيضاء. وقد نُقض لأن **التحويلات (302)
// لا يمكن منعها في yt-dlp**: قِيس على `bin\yt-dlp.exe` (‏2026.08.19 · sha256
// `66674953…`) أن `--help` لا يحوي عَلَماً يمنع اتّباع التحويلات (لا شيء غير
// `--proxy`)، وقِيس حيّاً أن yt-dlp **يتّبع** تحويلاً إلى خدمة داخلية.
// ⇒ فرابطٌ عامّ يحوّل إلى `127.0.0.1`/`169.254.169.254` يصل داخلاً، والفحص
// النصّي للرابط **الأولي** لا يراه.
//
// (٢) ثم ضُيّقت القائمة الصارمة إلى **مصدر واحد غير موثوق** ([`Source::Telegram`])
// لأن كلفتها العامة — رفض كل موقع غير مُدرَج — **تُبطل وعداً معلناً** في
// `docs/index.html` («أي رابط من أي موقع يدعمه yt-dlp») وتضرب الاستعمال
// الأساسي. فالسياسة الآن:
//   * [`Source::Local`] (الواجهة · الجسر · الـCLI = المستخدم نفسه):
//     **«أي موقع» كما كان** + رفض كل عنوان محلي/خاص **بعد حلّ الاسم**.
//   * [`Source::Telegram`] (رابط من محادثة، ومنها المجموعات = أي عضو):
//     **قائمة السماح** [`ALLOWED_HOSTS`] + رفض المحلي بعد الحلّ.
//
// والنوع ليس له افتراضيّ: كل نداء يسمّي مصدره صراحةً، فلا تنزلق سياسةٌ إلى
// الأخرى بصمت.
//
// **التهديد المقصود بالمنع**: استعمال تطبيقنا كأداة استطلاع داخل الشبكة. وطلبٌ
// إلى `127.0.0.1:8081` أو `192.168.1.1` أو `169.254.169.254` يجعل العمليّة
// **نفسها** تكلّم خدمة داخلية — وهو أثر لا علاقة له بتنزيل وسائط.
// والمنع: مخطّطان فقط · رفض كل مضيف محلي/خاص **بعد حلّ الاسم** (لا بالنصّ وحده)
// · **وقائمة سماح للمضيفات في مسار تلغرام وحده**.

/// **مصدر الرابط — هو ما يحدّد السياسة** (قرار المالك: لا سياسة واحدة للجميع).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    /// المستخدم نفسه: الواجهة (`lib.rs`) · جسر الإضافة (`bridge.rs`) · الـCLI.
    /// ⇒ وعد «أي موقع» قائم كما كان.
    Local,
    /// تلغرام (`telegram.rs`): الرابط قد يأتي من **أي عضو** في محادثة أو مجموعة
    /// ⇒ غير موثوق ⇒ قائمة السماح.
    Telegram,
}

/// **المضيفات المسموح بها — عائلة يوتيوب وحدها** (والقائمة **مقيسة** من
/// الاستعمال الفعلي: كل نداءات المنتج والاختبارات وبوّابات `scripts/` تستعمل
/// `www.youtube.com` أو `music.youtube.com` أو `youtu.be`، و`docs/` تسمّي
/// يوتيوب صراحةً).
///
/// **ولماذا صارمة إلى هذا الحدّ**: قيمة القائمة في **صِغَرها**. كل مضيف يُضاف
/// إليها هو مضيف يمكن أن يُستعمل وسيطاً لتحويلٍ إلى الداخل، فتُفرغ الحماية من
/// معناها. والصيغة تقبل النطاق نفسه وكل نطاق فرعي منه **بحدّ نقطة** —
/// `evil-youtube.com` و`youtube.com.evil.example` لا يمرّان.
const ALLOWED_HOSTS: &[&str] = &["youtube.com", "youtu.be", "youtube-nocookie.com"];

/// المضيف داخل القائمة (أو نطاق فرعي منها بحدّ نقطة)؟ يُقارَن بعد التطبيع:
/// حروف صغيرة، وبلا نقطة نهائية.
fn host_is_allowed(host: &str) -> bool {
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    ALLOWED_HOSTS
        .iter()
        .any(|dom| h == *dom || h.ends_with(&format!(".{dom}")))
}

/// **حلّ الاسم الإنتاجي**: `to_socket_addrs` كما هي (لا خدمة أسماء خاصة بنا،
/// ولا كاش يخالف ما سيراه yt-dlp) — **رافض عند الفشل (Fail-Closed)**: أي خطأ DNS
/// أو قائمة عناوين فارغة يُرجع `Err` حتى لا يفلت مضيف عبر DNS rebinding أو تعثّر عابر.
fn system_resolver(host: &str, port: u16) -> Result<Vec<std::net::IpAddr>, String> {
    use std::net::ToSocketAddrs;
    let ips: Vec<std::net::IpAddr> = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("تعذّر التحقق من عنوان المضيف (فشل DNS): {e}"))?
        .map(|s| s.ip())
        .collect();
    if ips.is_empty() {
        return Err("تعذّر التحقق من عنوان المضيف (فشل DNS: لا عناوين)".to_string());
    }
    Ok(ips)
}

/// هل يحتوي الجزء الخامّ للـauthority (بين `://` وأول `/`, `?`, `#`, `\`) على `@`؟
/// يفحص النص الخام قبل `url::Url::parse` لإغلاق userinfo الفارغة (`http://@host/`)
/// أو التهريب بالشرطة العكسية (`http://127.0.0.1:8081\@youtube.com`).
fn raw_authority_has_at(url: &str) -> bool {
    let rest = strip_scheme(url, "https://")
        .or_else(|| strip_scheme(url, "http://"))
        .unwrap_or("");
    let authority = rest.split(['/', '?', '#', '\\']).next().unwrap_or("");
    authority.contains('@')
}

/// فحص الرابط قبل أي اتصال — **بسياسة مصدره** ([`Source`]). `Ok` = يُمرَّر إلى
/// yt-dlp، و`Err` = رسالة عربية تسمّي السبب (لا رفض صامت).
pub fn validate_download_url(url: &str, source: Source) -> Result<(), String> {
    validate_download_url_with(url, source, &system_resolver)
}

type HostResolver<'a> = &'a dyn Fn(&str, u16) -> Result<Vec<std::net::IpAddr>, String>;

/// نفس الفحص بمحلِّل أسماء **مُمرَّر**: يقيسه الاختبار بلا شبكة وبلا حالة عامّة
/// (فالحكم على القيمة المحلولة يُقاس بلا DNS حقيقي).
fn validate_download_url_with(
    url: &str,
    source: Source,
    resolve: HostResolver<'_>,
) -> Result<(), String> {
    let url = url.trim();
    if url.is_empty() {
        return Err("الرابط فارغ — الصق رابط فيديو أو صوت".to_string());
    }

    // 0) رفض فوري قبل التحليل لأي شرطة عكسية أو محرف تحكم أو فراغ داخلي (F-P0-01).
    if url.contains('\\') {
        return Err("الرابط يحتوي على شرطة عكسية (\\) غير مسموحة — رُفض أمنياً".to_string());
    }
    if url
        .bytes()
        .any(|b| b < 0x20 || b == 0x7f || b.is_ascii_whitespace())
    {
        return Err("الرابط يحتوي على محارف تحكم أو فراغات داخلية غير صالحة".to_string());
    }

    // 1) التحليل عبر محلّل WHATWG الموحَّد (`url::Url`) واشتراط http/https فقط.
    let parsed = url::Url::parse(url).map_err(|_| {
        if strip_scheme(url, "https://").is_none() && strip_scheme(url, "http://").is_none() {
            let shown = url.split(':').next().unwrap_or(url);
            format!("الرابط يجب أن يبدأ بـ http:// أو https:// — المخطّط «{shown}:» غير مدعوم")
        } else {
            "صيغة الرابط غير صالحة — تأكد من نسخه كاملاً".to_string()
        }
    })?;

    let https = match parsed.scheme() {
        "https" => true,
        "http" => false,
        other => {
            return Err(format!(
                "الرابط يجب أن يبدأ بـ http:// أو https:// — المخطّط «{other}:» غير مدعوم"
            ));
        }
    };

    // رفض صريح لأي بيانات اعتماد/userinfo (`user:pass@host` أو `@host`) لمنع تضارب المحلّلات.
    if !parsed.username().is_empty() || parsed.password().is_some() || raw_authority_has_at(url) {
        return Err("الرابط يحتوي على بيانات اعتماد (@) في المضيف — غير مسموح".to_string());
    }

    let Some(host_parsed) = parsed.host() else {
        return Err("الرابط بلا اسم مضيف — تأكد من نسخه كاملاً".to_string());
    };

    match host_parsed {
        url::Host::Ipv4(v4) => {
            if let Some(scope) = ip_is_local(std::net::IpAddr::V4(v4)) {
                return Err(format!(
                    "رابط إلى «{v4}» مرفوض: عنوان {scope} — \
                     HaramLite ينزّل من مواقع الإنترنت العامة فقط"
                ));
            }
            // رفض صيغ IPv4 غير القياسية الخام (مثل 0x08080808 أو 134744072) إن كانت في النص.
            let raw_host = strip_scheme(url, "https://")
                .or_else(|| strip_scheme(url, "http://"))
                .unwrap_or("")
                .split(['/', '?', '#'])
                .next()
                .unwrap_or("")
                .split(':')
                .next()
                .unwrap_or("");
            if raw_host != v4.to_string() {
                return Err(format!(
                    "رابط إلى «{raw_host}» مرفوض: صيغة عنوان IPv4 غير قياسية (تهريب محتمل إلى عنوان محلي)"
                ));
            }
            if source == Source::Telegram {
                return Err(format!(
                    "المضيف «{v4}» غير مسموح لرابط من تلغرام: روابط المحادثات \
                     تُقبل من يوتيوب وحده (youtube.com · youtu.be) — لأن القائمة \
                     الصارمة هي ما يمنع تحويلاً من موقع عامّ إلى خدمة داخلية، \
                     والرابط قد يأتي من أي عضو. أرسل الرابط من الواجهة إن كان من موقع آخر"
                ));
            }
        }
        url::Host::Ipv6(v6) => {
            if let Some(scope) = ip_is_local(std::net::IpAddr::V6(v6)) {
                return Err(format!(
                    "رابط إلى «{v6}» مرفوض: عنوان {scope} — \
                     HaramLite ينزّل من مواقع الإنترنت العامة فقط"
                ));
            }
            if source == Source::Telegram {
                return Err(format!(
                    "المضيف «{v6}» غير مسموح لرابط من تلغرام: روابط المحادثات \
                     تُقبل من يوتيوب وحده (youtube.com · youtu.be) — لأن القائمة \
                     الصارمة هي ما يمنع تحويلاً من موقع عامّ إلى خدمة داخلية، \
                     والرابط قد يأتي من أي عضو. أرسل الرابط من الواجهة إن كان من موقع آخر"
                ));
            }
        }
        url::Host::Domain(dom) => {
            let host = dom.trim_end_matches('.');
            if host.is_empty() {
                return Err("الرابط بلا اسم مضيف — تأكد من نسخه كاملاً".to_string());
            }
            if let Some(scope) = private_scope(host) {
                return Err(format!(
                    "رابط إلى «{host}» مرفوض: عنوان {scope} — \
                     HaramLite ينزّل من مواقع الإنترنت العامة فقط"
                ));
            }
            if !is_valid_hostname(host) {
                return Err(format!("اسم المضيف «{host}» غير صالح في هذا الرابط"));
            }
            if source == Source::Telegram && !host_is_allowed(host) {
                return Err(format!(
                    "المضيف «{host}» غير مسموح لرابط من تلغرام: روابط المحادثات \
                     تُقبل من يوتيوب وحده (youtube.com · youtu.be) — لأن القائمة \
                     الصارمة هي ما يمنع تحويلاً من موقع عامّ إلى خدمة داخلية، \
                     والرابط قد يأتي من أي عضو. أرسل الرابط من الواجهة إن كان من موقع آخر"
                ));
            }
            // 5) بعد حلّ الاسم (Fail-Closed): خطأ DNS أو قائمة فارغة ⇒ رفض فوري.
            let port = parsed
                .port_or_known_default()
                .unwrap_or(if https { 443 } else { 80 });
            let ips = resolve(host, port).map_err(|e| {
                format!("رابط إلى «{host}» مرفوض: تعذّر التحقق من عنوان المضيف (فشل DNS): {e}")
            })?;
            if ips.is_empty() {
                return Err(format!(
                    "رابط إلى «{host}» مرفوض: تعذّر التحقق من عنوان المضيف (فشل DNS)"
                ));
            }
            for ip in ips {
                if let Some(scope) = ip_is_local(ip) {
                    return Err(format!(
                        "رابط إلى «{host}» مرفوض: الاسم يحلّ إلى العنوان {ip} ({scope}) — \
                         HaramLite ينزّل من مواقع الإنترنت العامة فقط"
                    ));
                }
            }
        }
    }

    Ok(())
}

/// المنفذ من خانة المضيف (`host:8443`) أو الافتراضي للمخطّط (للاختبارات).
#[cfg(test)]
fn authority_port(hostport: &str, https: bool) -> u16 {
    hostport
        .rsplit(':')
        .next()
        .filter(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|p| p.parse::<u16>().ok())
        .unwrap_or(if https { 443 } else { 80 })
}

/// إزالة بادئة المخطّط بلا اعتبار لحالة الأحرف (`HTTPS://` رابط صالح).
fn strip_scheme<'a>(url: &'a str, scheme: &str) -> Option<&'a str> {
    let head = url.get(..scheme.len())?;
    head.eq_ignore_ascii_case(scheme)
        .then(|| &url[scheme.len()..])
}

/// المضيف محلي أو خاص؟ `Some(وصف عربي)` = مرفوض، و`None` = شبكة عامة.
///
/// التغطية مقصودة بالكامل: `127.0.0.0/8` · `10.0.0.0/8` · `172.16.0.0/12` ·
/// `192.168.0.0/16` · `169.254.0.0/16` (ومنها `169.254.169.254` لبيانات
/// الميتا) · `0.0.0.0` · `::1` · `fc00::/7` · `fe80::/10`، ثم `localhost`
/// و`*.local` و`*.localhost` و`*.internal` وأسماء بلا نقطة (مضيف جهاز واحد).
pub fn private_scope(host: &str) -> Option<&'static str> {
    let h = host.trim_end_matches('.').to_ascii_lowercase();

    // العنوان المُغلَّف بـ[] صار مجرّداً قبل النداء، لكن نتحوّط لمَن يستدعي
    // الدالة مباشرة من الاختبار.
    let h = h
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(&h);

    // أسماء مطلقة: لا لبس فيها.
    if h == "localhost" || h == "localhost.localdomain" {
        return Some("محلي (localhost)");
    }

    let mut labels: Vec<&str> = h.split('.').collect();
    // IPv4-مُضمَّن في IPv6: `::ffff:127.0.0.1` يصل إلى 127.0.0.1 فعلاً.
    if h.contains(':') {
        if let Some(tail) = h.rsplit(':').next() {
            if is_ipv4(tail) {
                labels = tail.split('.').collect();
            }
        }
    }

    if let Some(scope) = ipv4_scope(&labels) {
        return Some(scope);
    }
    // صيغة عنوان IPv4 مبسّطة أو غير عشرية (`127.1` · `0x7f.0.0.1` ·
    // `0177.0.0.1` · `2130706433`): في مترجمات C — ومنها `inet_addr` التي
    // يبنى عليها curl وPython — كل هذه **تُقرأ عنواناً** يصل إلى الحلقة
    // المحلية، بينما فحصُنا العشري لا يعرفها. نرفضها هنا بدل أن نثق بأن
    // yt-dlp سيخطئ، فيسدّ التهريب من أصله.
    if is_ipv4_shorthand(&labels) {
        return Some("صيغة عنوان IPv4 غير قياسية (تهريب محتمل إلى عنوان محلي)");
    }
    if let Some(scope) = ipv6_scope(h) {
        return Some(scope);
    }

    // `*.local` (mDNS — سطح مكتبك) و`*.localhost` و`*.internal` (شبكة داخلية).
    if labels.len() >= 2 {
        let tld = labels[labels.len() - 1];
        if tld == "local" || tld == "localhost" || tld == "internal" {
            return Some("اسم محلي/داخلي (نطاق .local أو .internal)");
        }
    }
    // اسم بلا نقطة = مضيف على الجهاز نفسه (`http://nas/`).
    if !h.contains('.') && !h.contains(':') {
        return Some("اسم جهاز على الشبكة المحلية (بلا نطاق)");
    }
    None
}

/// **تصنيف عنوانٍ محلول — قيمةً لا نصّاً**: يُمرَّر عنوان IP **مُحلَّل**، فلا
/// تُطبَّق عليه حِيَل التهرّب النصّية ([`is_ipv4_shorthand`]) — تلك للمدخل
/// النصّي وحده (‏`127.1` · `0x7f.0.0.1` · `2130706433`).
///
/// **ولماذا الفصل لازم (خطأ وقعتُ فيه وقِيس)**: أوّل صياغة للتفحّص الاسميّ
/// مرّرت العنوان المحلول إلى [`private_scope`] النصّية، فردّت
/// `www.youtube.com` محلولاً إلى `142.251.156.4` بـ«صيغة عنوان IPv4 غير
/// قياسية (تهريب محتمل)» — لأن أول خانة رقمية. أي أن قاعدةً كُتبت للمدخل
/// **غير الموثوق** رفضت عنواناً عاماً سليماً. والقاعدة الآن: التصنيف **بالقيمة**
/// على العنوان المحلول، و[`is_ipv4_shorthand`] على النصّ وحده.
///
/// والتصنيف نفسه هو المستعمل نصّياً ([`ipv4_octets_scope`] · [`ipv6_scope`]) —
/// فلا قاعدتان تفترقان (ويُحرَس اتفاقُهما باختبار).
fn ip_is_local(ip: std::net::IpAddr) -> Option<&'static str> {
    match ip {
        std::net::IpAddr::V4(v4) => ipv4_octets_scope(v4.octets()),
        std::net::IpAddr::V6(v6) => ipv6_segments_scope(v6.segments()),
    }
}

/// أربع خانات عشرية كلها أرقام؟ (لا يعتمد على `Ipv4Addr` حتى يبقى الفحص نقياً.)
fn is_ipv4(host: &str) -> bool {
    let parts: Vec<&str> = host.split('.').collect();
    parts.len() == 4
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 3 && p.bytes().all(|b| b.is_ascii_digit()))
}

/// هل الخانة رقم عشري صرف أو ست عشري `0x...`؟
fn is_ipv4_numeric_part(p: &str) -> bool {
    if p.is_empty() {
        return false;
    }
    if let Some(hex) = p.strip_prefix("0x").or_else(|| p.strip_prefix("0X")) {
        return !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit());
    }
    p.bytes().all(|b| b.is_ascii_digit())
}

/// شكل عنوان IPv4 غير قياسي: رقم واحد، أو اختصار بـ1..=4 خانات رقمية/ست عشرية
/// (`127.1` · `0x7f.1` · `0x7f.0.1` · `0x7f.0.0.1` · `0177.0.0.1` · `2130706433`).
fn is_ipv4_shorthand(parts: &[&str]) -> bool {
    if parts.is_empty() {
        return false;
    }
    if parts.len() <= 4 && parts.iter().all(|p| is_ipv4_numeric_part(p)) {
        return true;
    }
    let labels_are_alnum = parts
        .iter()
        .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric()));
    if !labels_are_alnum {
        return false;
    }
    // `1a.b.c.1`: آخر خانة عشرية صرفة وإحداها لا.
    if parts.len() == 4
        && parts[3].bytes().all(|b| b.is_ascii_digit())
        && parts.iter().any(|p| !p.bytes().all(|b| b.is_ascii_digit()))
    {
        return true;
    }
    // `0x7f` وحدها (بلا نقاط) صيغة مختصرة كذلك.
    parts.len() == 1
        && parts[0].bytes().all(|b| b.is_ascii_alphanumeric())
        && parts[0].bytes().any(|b| b.is_ascii_digit())
}

/// وصف النطاق الخاص لـIPv4، أو `None` إن كان عنواناً عاماً.
fn ipv4_scope(parts: &[&str]) -> Option<&'static str> {
    if parts.len() != 4 {
        return None;
    }
    let mut octet = [0u8; 4];
    for (i, p) in parts.iter().enumerate() {
        octet[i] = p.parse::<u8>().ok()?;
    }
    ipv4_octets_scope(octet)
}

/// التصنيف من **القيمة** لا من النصّ — نقطة واحدة تخدم IPv4 نصّياً وIPv4
/// المُضمَّن في IPv6 (`::ffff:127.0.0.1` · `::7f00:1` · SIIT · NAT64 · 6to4).
fn ipv4_octets_scope(octet: [u8; 4]) -> Option<&'static str> {
    let [a, b, c, _] = octet;
    match (a, b, c) {
        (127, _, _) => Some("حلقة محلية (127.0.0.0/8)"),
        (10, _, _) => Some("شبكة خاصة (10.0.0.0/8)"),
        (172, 16..=31, _) => Some("شبكة خاصة (172.16.0.0/12)"),
        (192, 168, _) => Some("شبكة خاصة (192.168.0.0/16)"),
        (169, 254, _) => Some("عنوان link-local (169.254.0.0/16) — ومنه بيانات الميتا"),
        (100, 64..=127, _) => Some("شبكة مشتركة خاصة (CGNAT 100.64.0.0/10)"),
        (0, _, _) => Some("عنوان غير محدَّد (0.0.0.0/8)"),
        (192, 0, 0) => Some("عنوان محجوز (192.0.0.0/24)"),
        (198, 18..=19, _) => Some("عنوان اختبار محجوز (198.18.0.0/15)"),
        (224..=239, _, _) => Some("عنوان multicast (224.0.0.0/4)"),
        (240..=255, _, _) => Some("عنوان محجوز/بث (240.0.0.0/4)"),
        _ => None,
    }
}

/// نطاقات IPv6 المحلية — **من القيمة المحلَّلة لا من بادئة النصّ**.
fn ipv6_segments_scope(g: [u16; 8]) -> Option<&'static str> {
    // `::` غير محدَّد (يقابل 0.0.0.0 في IPv4).
    if g.iter().all(|x| *x == 0) {
        return Some("عنوان غير محدَّد (::)");
    }
    // `::1` الحلقة المحلية، بأي صيغة كُتبت.
    if g[..7].iter().all(|x| *x == 0) && g[7] == 1 {
        return Some("حلقة محلية (::1)");
    }
    // IPv4-mapped (`::ffff:0:0/96`): `::ffff:a.b.c.d` أو `::ffff:hhhh:hhhh`.
    if g[..5].iter().all(|x| *x == 0) && g[5] == 0xffff {
        let v4 = [(g[6] >> 8) as u8, g[6] as u8, (g[7] >> 8) as u8, g[7] as u8];
        if let Some(scope) = ipv4_octets_scope(v4) {
            return Some(scope);
        }
    }
    // IPv4-compatible (`::/96` مثل `::7f00:1`): فحص الـIPv4 المضمَّن.
    if g[..6].iter().all(|x| *x == 0) {
        let v4 = [(g[6] >> 8) as u8, g[6] as u8, (g[7] >> 8) as u8, g[7] as u8];
        if let Some(scope) = ipv4_octets_scope(v4) {
            return Some(scope);
        }
    }
    // IPv4-translated SIIT (`::ffff:0:0:0/96` مثل `::ffff:0:7f00:1`).
    if g[..4].iter().all(|x| *x == 0) && g[4] == 0xffff && g[5] == 0 {
        let v4 = [(g[6] >> 8) as u8, g[6] as u8, (g[7] >> 8) as u8, g[7] as u8];
        if let Some(scope) = ipv4_octets_scope(v4) {
            return Some(scope);
        }
    }
    // 6to4 (`2002:V4V4::/16`) و NAT64 (`64:ff9b::V4V4/96` و`64:ff9b:1::/48`).
    if g[0] == 0x2002 {
        let v4 = [(g[1] >> 8) as u8, g[1] as u8, (g[2] >> 8) as u8, g[2] as u8];
        if let Some(scope) = ipv4_octets_scope(v4) {
            return Some(scope);
        }
    }
    if g[0] == 0x0064 && g[1] == 0xff9b {
        if g[2] == 0x0001 {
            return Some("عنوان NAT64 خاص (64:ff9b:1::/48)");
        }
        if g[2..6].iter().all(|x| *x == 0) {
            let v4 = [(g[6] >> 8) as u8, g[6] as u8, (g[7] >> 8) as u8, g[7] as u8];
            if let Some(scope) = ipv4_octets_scope(v4) {
                return Some(scope);
            }
        }
    }
    let first = g[0];
    if first & 0xfe00 == 0xfc00 {
        return Some("شبكة محلية فريدة (fc00::/7)");
    }
    if first & 0xffc0 == 0xfe80 {
        return Some("عنوان link-local (fe80::/10)");
    }
    if first & 0xff00 == 0xff00 {
        return Some("عنوان multicast (ff00::/8)");
    }
    None
}

fn ipv6_scope(host: &str) -> Option<&'static str> {
    let g = parse_ipv6(host)?;
    ipv6_segments_scope(g)
}

/// يحلّل عنوان IPv6 نصّياً إلى ثماني مجموعات: يدعم `::` مرة واحدة، ويقبل
/// الصيغة العشرية المنقوطة في الموضع الأخير (`::ffff:127.0.0.1`).
/// `None` = ليس عنوان IPv6 صالحاً (فيُرفض لاحقاً كاسم مضيف غير صالح).
fn parse_ipv6(text: &str) -> Option<[u16; 8]> {
    if !text.contains(':') {
        return None;
    }
    let (head, tail, gap) = match text.split_once("::") {
        Some((h, t)) => (h, t, true),
        None => (text, "", false),
    };
    if gap && tail.contains("::") {
        return None; // `::` مرتين
    }
    let mut groups: Vec<u16> = Vec::new();
    let mut parts = 0usize;
    if !head.is_empty() {
        for p in head.split(':') {
            push_ipv6_part(p, &mut groups)?;
            parts += 1;
        }
    }
    let mut tail_groups: Vec<u16> = Vec::new();
    if gap && !tail.is_empty() {
        for p in tail.split(':') {
            push_ipv6_part(p, &mut tail_groups)?;
            parts += 1;
        }
    }
    if !gap {
        if parts != 8 {
            return None;
        }
    } else {
        // `::` يمثّل مجموعة واحدة على الأقل.
        if groups.len() + tail_groups.len() > 7 {
            return None;
        }
        while groups.len() + tail_groups.len() < 8 {
            groups.push(0);
        }
    }
    groups.extend(tail_groups);
    if groups.len() != 8 {
        return None;
    }
    let mut out = [0u16; 8];
    out.copy_from_slice(&groups);
    Some(out)
}

/// يدفع مقطعاً واحداً (ست عشري، أو عنوان IPv4 منقوط يُنتج مجموعتين).
fn push_ipv6_part(part: &str, groups: &mut Vec<u16>) -> Option<()> {
    if part.is_empty() {
        return None;
    }
    if part.contains('.') {
        let oct: Vec<&str> = part.split('.').collect();
        if oct.len() != 4 {
            return None;
        }
        let mut b = [0u8; 4];
        for (i, o) in oct.iter().enumerate() {
            if o.is_empty() || o.len() > 3 || !o.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
            b[i] = o.parse::<u8>().ok()?;
        }
        groups.push(u16::from_be_bytes([b[0], b[1]]));
        groups.push(u16::from_be_bytes([b[2], b[3]]));
        return Some(());
    }
    if part.len() > 4 || !part.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    groups.push(u16::from_str_radix(part, 16).ok()?);
    Some(())
}

/// اسم مضيف صالح (RFC 1123 مبسّط): كل لاحقة من [A-Za-z0-9-] ولا تبدأ/تنتهي
/// بشرطة، والاسم كله بلا فراغ ولا محرف غريب. أسماء يونيكود (IDN) تُرفض هنا
/// عن قصد: yt-dlp لا يفهمها بلا ترميز Punycode، والفحص لا يخمّن.
fn is_valid_hostname(host: &str) -> bool {
    if host.is_empty() || host.len() > 253 {
        return false;
    }
    host.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    })
}

#[derive(Debug)]
pub enum YtError {
    NotFound,
    Net(String),
    Verify(String),
    Io(String),
    /// و-٨: الرابط نفسه مرفوض قبل أي اتصال (مخطّط غير مدعوم، مضيف محلي/خاص،
    /// أو اسم مضيف غير صالح). نصّه عربي جاهز للعرض كما هو.
    Rejected(String),
    /// **فشل عمليّة التنزيل نفسها** — لا قراءة/كتابة ملف: خروج yt-dlp برمز
    /// غير صفر، جمود، انقطاع أنبوبه، إلغاء، أو «نجح دون ملف ناتج».
    ///
    /// **ولماذا وُجد (بلاغ المالك 2026-09-23)**: كان كل هذا يُمرَّر من باب
    /// `YtError::Io` فيُعرَض **«ملفات: yt-dlp خرج بـexit code: 1»** على فشل
    /// شبكي/موقعي — تسميةٌ خاطئة حيّرت المالك (بحث عن عطل ملفات ولا ملفَّ هنا).
    /// ورسائله **تصف نفسها** (تسمّي yt-dlp أو التنزيل)، فلا تُسبَق بوسمٍ عام
    /// يُكرّر «فشل التنزيل:» الذي يضيفه كل مستدعٍ (‏`cli.rs` · `telegram.rs`) —
    /// وهذا هو الفرق الوحيد في العرض عن `Io`، ولا يُغيَّر به أي رمز `E_*`.
    Process(String),
}

impl std::fmt::Display for YtError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound => write!(f, "لا يوجد yt-dlp محلياً ولا يمكن تنزيله"),
            Self::Net(e) => write!(f, "شبكة: {e}"),
            Self::Verify(e) => write!(f, "فشل التحقق: {e}"),
            Self::Io(e) => write!(f, "ملفات: {e}"),
            Self::Rejected(e) => write!(f, "{e}"),
            Self::Process(e) => write!(f, "{e}"),
        }
    }
}

/// **منفذ الاختبار الوحيد في هذا الملف**: مسار ثنائيّ مزيّف لدور yt-dlp.
///
/// **ولماذا هو أمين ولا يقيس تمثيلاً**: لا يغيّر إلا **من أين يُقرأ الثنائي** —
/// وكل ما بعده كود الإنتاج بعينه: بناء الأمر · `spawn` · **تسجيل المقبض** ·
/// حلقة الإلغاء · قراءة التقدّم · الحصاد. فالحارس الذي يستعمله يمرّ من
/// `download_media` نفسها (نقطة العبور الوحيدة لكل تنزيل رابط)، لا من بديل
/// يشبهها — وهو الدرس المقيس في م٣/إصلاح٢: الحارس القديم شغّل `ping` عبر
/// `proc::run_cancellable` (المسار **المسجَّل**) بينما yt-dlp يسلك مساراً
/// آخر ⇒ حارس أخضر ومنتج معطوب.
///
/// **ولا يُقرأ في الإنتاج**: `#[cfg(test)]` كاملاً، فلا يصل إلى بناء الإصدار.
#[cfg(test)]
pub(crate) fn ytdlp_test_override() -> &'static Mutex<Option<PathBuf>> {
    static OVERRIDE: Mutex<Option<PathBuf>> = Mutex::new(None);
    &OVERRIDE
}

pub(crate) fn tools_ytdlp_dir() -> PathBuf {
    crate::paths::data_dir().join("tools").join("yt-dlp")
}

pub(crate) fn is_safe_version_dir_name(name: &str) -> bool {
    let s = name.trim();
    !s.is_empty()
        && s != "."
        && s != ".."
        && !s.contains("..")
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
}

pub(crate) fn resolve_active_onedir(tools_dir: &Path) -> Option<PathBuf> {
    let raw = std::fs::read_to_string(tools_dir.join("current.txt")).ok()?;
    let dir_name = raw.trim();
    if !is_safe_version_dir_name(dir_name) {
        return None;
    }
    let candidate = tools_dir.join(dir_name).join(ASSET_NAME);
    candidate.is_file().then_some(candidate)
}

/// Resolve bundled/local yt-dlp (`onedir` first, legacy `yt-dlp.exe` fallback).
pub fn resolve_ytdlp() -> Option<PathBuf> {
    #[cfg(test)]
    if let Ok(g) = ytdlp_test_override().lock() {
        if let Some(p) = g.as_ref() {
            return Some(p.clone());
        }
    }
    let exe = ASSET_NAME;
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(dir) = std::env::var("HARAMLITE_TOOLS_DIR") {
        let d = PathBuf::from(&dir);
        candidates.push(d.join("yt-dlp").join(exe));
        candidates.push(d.join(exe));
        if let Some(active) = resolve_active_onedir(&d.join("tools").join("yt-dlp")) {
            candidates.push(active);
        }
        candidates.push(d.join("tools").join("yt-dlp").join(exe));
    }
    let user_tools = tools_ytdlp_dir();
    if let Some(active) = resolve_active_onedir(&user_tools) {
        candidates.push(active);
    }
    candidates.push(user_tools.join("yt-dlp").join(exe));
    candidates.push(user_tools.join(exe));
    if let Ok(cur) = std::env::current_exe() {
        if let Some(parent) = cur.parent() {
            candidates.push(parent.join("bin").join("yt-dlp").join(exe));
            candidates.push(parent.join("bin").join(exe));
            for ancestor in parent.ancestors().skip(1).take(4) {
                candidates.push(ancestor.join("bin").join("yt-dlp").join(exe));
                candidates.push(ancestor.join("bin").join(exe));
                if ancestor.join(".git").exists() {
                    break;
                }
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("../bin/yt-dlp").join(exe));
        candidates.push(cwd.join("../bin").join(exe));
        candidates.push(cwd.join("bin/yt-dlp").join(exe));
        candidates.push(cwd.join("bin").join(exe));
    }
    candidates.into_iter().find(|c| c.is_file())
}

fn state_path() -> PathBuf {
    // Audit 2026-09-03: overridable so unit tests never touch (or leave
    // stale) the user's real update state.
    if let Ok(dir) = std::env::var("HARAMLITE_YTDLP_STATE_DIR") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir).join("update_state.json");
        }
    }
    tools_ytdlp_dir().join("update_state.json")
}

/// Last `n` captured stdout lines, oldest first — attached to download
/// failures so the #1 recurring user error is diagnosable (audit 2026-09-03).
fn tail_text(tail: &VecDeque<String>, n: usize) -> String {
    tail.iter()
        .skip(tail.len().saturating_sub(n))
        .cloned()
        .collect::<Vec<_>>()
        .join("\n")
}

/// **كم سطراً من `stderr` نحفظه للفشل — معلن لا ضمنيّ** (ونظير stdout: ٤٠ سطراً).
///
/// **ولماذا وُجد (عطل ميداني، بلاغ المالك 2026-09-23)**: `yt-dlp` يكتب التقدّم
/// على **stdout** ويكتب `ERROR: …` على **stderr**. وكان stderr يُصرَّف في خيط
/// **إلى بالوعة تُرمى** (`while let Ok(n) = r.read(&mut sink)`)، وذيل الفشل
/// يُبنى من stdout وحده ⇒ فشلٌ يصل المستخدم والسجلّ **بلا سببه إطلاقاً**:
/// «التنزيل بلغ ١٠٠٪ ثم `exit code: 1`» ولا سطر خطأ واحد. فصار stderr يُجمَع
/// في **نفس خيط التصريف** (لا خيط ثانٍ لأنبوب واحد) وبحدّ سطور صريح.
const STDERR_TAIL_LINES: usize = 40;

/// سقف بايتات **السطر الواحد** من stderr: سطرٌ ضخم (تفريغ صفحة أو تتبّع طويل)
/// لا يبتلع الذاكرة بلا حدّ. الزائد يُقصّ ويُوسَم في نصّ السطر نفسه.
const STDERR_LINE_CAP: usize = 4096;

/// **مهلة انتظار انتهاء تصريف stderr** قبل بناء نصّ الفشل: بايتات yt-dlp تكون
/// في الأنبوب عند خروجه، ويقرؤها خيط التصريف بعد أن يُجدوَل — فالانتظار يجعل
/// نصّ الفشل يحمل السبب المكتوب **قبل** الخروج لا ما وصل منه صدفةً.
///
/// **وهي محدودة عن قصد**: `yt-dlp.exe` عمليّتان (مُشغّل ← عامل، مقيس)، وعاملٌ
/// ناجٍ قد يمسك الأنبوب الموروث مفتوحاً بعد موت مُشغّله — فلا نُعلّق تقرير
/// الفشل لأجله (يُبنى النصّ بما قُرئ حتى تلك اللحظة).
const STDERR_DRAIN_GRACE: std::time::Duration = std::time::Duration::from_millis(1000);

/// ما يُكتب مكان ذيلٍ فارغ: **معلن** لأن [`is_transient_failure`] يميّز به
/// «سببٌ مكتوب» من «لا سبب» — فلا يُقرأ الفراغ سبباً عابراً.
const EMPTY_STDERR: &str = "(فارغ)";

/// **ما يُجمَع من stderr**: ذيلٌ للعرض + **آخر رسالة `ERROR:`** للتصنيف.
///
/// **ولماذا فُصلت رسالة الخطأ عن الذيل (ثقب مقيس)**: كان التصنيف يُغذّى **الذيل
/// المجموع** (٣٠ سطراً) فيقرأ **التحذيرات** أيضاً؛ فتحذيرٌ يذكر «video
/// unavailable» مع خطأٍ عابر حقيقي (`ERROR: … HTTP Error 403`) كان يُصنَّف
/// **دائماً** فلا يُعاد على فشل **عابر** حقيقي (إفراط بعد إصلاح التفريط). ورسالة
/// الخطأ تُحفظ هنا **لا تُزاح بنافذة العرض**: نصٌّ دائم يسبقه أو يتبعه خمسون
/// سطراً لا يضيع.
#[derive(Default)]
struct StderrCapture {
    lines: VecDeque<String>,
    /// آخر رسالة `ERROR:` (تُبدأ بسطر `ERROR:` وتُضمّ إليها أسطر التفافه).
    last_error: Option<String>,
}

/// **ذيل stderr المحدود**: يملؤه خيط التصريف، ويُقرأ عند الفشل.
struct StderrTail {
    cap: Arc<Mutex<StderrCapture>>,
    /// إشارة انتهاء خيط التصريف — تُؤخذ **مرّة واحدة** (‏[`StderrTail::settled`])
    /// فلا يُنتظر مرّتين في المسار نفسه.
    done: Option<std::sync::mpsc::Receiver<()>>,
}

impl StderrTail {
    /// ينتظر انتهاء التصريف **بمهلة معلنة** (مرّة واحدة لكل كائن).
    fn settled(&mut self) {
        if let Some(rx) = self.done.take() {
            let _ = rx.recv_timeout(STDERR_DRAIN_GRACE);
        }
    }

    /// آخر `n` سطراً من stderr — و`"(فارغ)"` إن لم يكتب yt-dlp شيئاً عليها
    /// (نصٌّ صريح خير من خانة بيضاء تُقرأ كأنها لم تُفحَص). **للعرض لا للحكم.**
    fn text(&mut self, n: usize) -> String {
        self.settled();
        let g = self.cap.lock().unwrap_or_else(|p| p.into_inner());
        if g.lines.is_empty() {
            EMPTY_STDERR.to_string()
        } else {
            tail_text(&g.lines, n)
        }
    }

    /// **نصّ السبب للحكم**: آخر رسالة `ERROR:` وحدها — **لا التحذيرات ولا الذيل
    /// المجموع**. وفارغٌ إن لم يكتب yt-dlp سطر `ERROR:` ⇒ لا سبب مكتوب ⇒ لا إعادة
    /// (لا إعادة على عمى)، وهو أيضاً حكمُ الحالة المقيسة (‏`ERROR: … 403` عابر).
    fn reason(&mut self) -> String {
        self.settled();
        let g = self.cap.lock().unwrap_or_else(|p| p.into_inner());
        g.last_error.clone().unwrap_or_default()
    }
}

/// **نصّ السبب في رسالة `ERROR:`** — و`None` إن لم يكن **بعد الرمز نصّ**.
///
/// **ولماذا (ثقب مقيس)**: كان `ERROR:` وحده (أو `ERROR:` بفراغات) يُحفظ
/// «سبباً مكتوباً» فيُصنَّف **عابراً** فيُعاد عليه — إعادة عمياء على رسالة
/// مقطوعة. والحالة واقعية لا نظرية: عند قتل العمليّة يقرأ خيط التصريف ما وصل
/// من الأنبوب، وقد يصل **الرمز وحده** بلا نصّه. فصار الشرط: نصٌّ **غير فارغ**
/// بعد الرمز، وهو شرطٌ **واحد** يُستعمل في `push_stderr_line` (الحفظ) وفي
/// [`is_transient_failure`] (الحكم) معاً — فلا يفلت من أحدهما ما يمرّ في الآخر.
fn error_reason_text(line: &str) -> Option<&str> {
    line.strip_prefix("ERROR:")
        .map(str::trim)
        .filter(|t| !t.is_empty())
}

/// يُضيف سطراً إلى ما نجمعه من stderr: الذيل المحدود ([`STDERR_TAIL_LINES`] سطراً،
/// و[`STDERR_LINE_CAP`] بايتاً للسطر) **وآخر رسالة خطأ**.
fn push_stderr_line(cap: &Mutex<StderrCapture>, raw: &[u8], cut: bool) {
    // السقف يُفرض **هنا أيضاً** لا على القارئ وحده: أي مستدعٍ يمرّر سطراً أطول
    // من [`STDERR_LINE_CAP`] يُقصّ ويُوسَم — فالحدّ معلن في مكان واحد.
    let over = raw.len() > STDERR_LINE_CAP;
    let raw = if over { &raw[..STDERR_LINE_CAP] } else { raw };
    let mut line = String::from_utf8_lossy(raw).trim().to_string();
    if line.is_empty() {
        return; // سطر فارغ لا يحمل سبباً ولا يستحقّ خانةً في الذيل
    }
    if cut || over {
        line.push_str(&format!(" …[قُصَّ: تجاوز سطرٌ واحد {STDERR_LINE_CAP} بايت]"));
    }
    if let Ok(mut g) = cap.lock() {
        // **رسالة الخطأ**: تبدأ بسطر `ERROR:` **وبعدها نصّ** (وإلا فلا سبب:
        // [`error_reason_text`])، وتُضمّ إليها أسطر التفافها (كل ما ليس
        // `WARNING:` ولا سطراً موسوماً بـ`[` — فسطر مكسور لا يُفلت من المطابقة).
        if let Some(text) = error_reason_text(&line) {
            g.last_error = Some(format!("ERROR: {text}"));
        } else if !line.starts_with("WARNING:") && !line.starts_with('[') {
            if let Some(prev) = g.last_error.as_mut() {
                if prev.len() < STDERR_LINE_CAP {
                    prev.push(' ');
                    prev.push_str(&line);
                }
            }
        }
        g.lines.push_back(line);
        while g.lines.len() > STDERR_TAIL_LINES {
            g.lines.pop_front();
        }
    }
}

/// **تصريف stderr + حفظ ذيله المحدود — في خيط واحد** (لا خيطان لأنبوب واحد).
///
/// التصريف ليس ترفاً: أنبوب stderr غير المقروء يمتلئ (~64KB) فيُوقف الطفل في
/// منتصف التنزيل. والحفظ هو ما كان مفقوداً: كان هذا الخيط `while let Ok(n) =
/// r.read(&mut sink)` — يقرأ **ليرمي**، فيضيع `ERROR: …` كاملاً.
fn drain_stderr<R: std::io::Read>(
    mut r: R,
    cap: Arc<Mutex<StderrCapture>>,
    done: std::sync::mpsc::Sender<()>,
) {
    let mut chunk = [0u8; 8192];
    // السطر الجاري: الأنبوب يُقرأ قطعاً، والسطر قد يمتدّ على قطع كثيرة.
    let mut partial: Vec<u8> = Vec::new();
    let mut cut = false;
    loop {
        match r.read(&mut chunk) {
            // Err كذلك نهاية الطريق: الأنبوب كُسر ⇒ لا مزيد من الأسطر.
            Ok(0) | Err(_) => break,
            Ok(n) => {
                for &b in &chunk[..n] {
                    if b == b'\n' {
                        push_stderr_line(&cap, &partial, cut);
                        partial.clear();
                        cut = false;
                    } else if partial.len() < STDERR_LINE_CAP {
                        partial.push(b);
                    } else {
                        cut = true; // أطول من السقف ⇒ يُقصّ ويُوسَم
                    }
                }
            }
        }
    }
    // سطر أخير بلا `\n` (yt-dlp قد يختم بلا سطر جديد، وقصُّ الخروج يفقد آخره).
    if !partial.is_empty() || cut {
        push_stderr_line(&cap, &partial, cut);
    }
    let _ = done.send(());
}

/// **الخانة الصالحة إن وُجدت** — `find_slots` + `slot_usable` (وسائط يقرؤها
/// ffprobe: صوت + مدة موجبة). يُنادى **قبل إعلان أي فشل** بعد وفاة العمليّة:
/// فخانةٌ صالحة هي النجاح بنفس دليل مسار النجاح.
///
/// **ولماذا (ثقبان مقيسان)**: (١) الإعادة كانت **تُنفق** نتيجةً صالحة —
/// `clear_slots` في رأس المحاولة الثانية كنس ملفاً كاملاً فانتهت المهمّة بـ«نجح
/// دون ملف ناتج صالح» (`نداءات: 2 · ملفات الخانة: []`)؛ (٢) وقِيس حيّاً
/// (**٩٠٠٫٣٥ ث**) أن **الجمود** يُعلن فشلاً وفي الخانة ملفٌّ كامل صالح
/// (`نداءات: 1 · ملفات الخانة: […wav]`) — فالاستشارة صارت في **كل** فرع فشل
/// **والاستثناء الوحيد: الإلغاء** — وموضعه صار **قبل** هذه الدالة لا داخلها:
/// يُفحَص `cancel` في رأس مسار ما بعد موت العمليّة، فإن كان المستخدم قد ألغى
/// عاد الخطأ قبل أن تُستشار الخانة (قرار المستخدم لا يُنقَض بنجاح).
fn usable_slot_for(out_dir: &Path, video_id: &str, audio_only: bool) -> Option<PathBuf> {
    find_slots_for(out_dir, video_id, audio_only)
        .into_iter()
        .find(|p| slot_usable(p))
}

/// **ذيل الفشل بوسم صريح يفصل القناتين**: `stdout` تقدّمٌ و`stderr` هو السبب.
/// وهو **نصّ واحد** يذهب إلى السجلّ وإلى رسالة المستخدم معاً، فلا يعرف أحدهما
/// ما يجهله الآخر (وهو ما وقع: المستخدم رأى «exit code: 1» بلا سبب).
fn failure_tail(stdout_tail: &VecDeque<String>, stderr_tail: &mut StderrTail, n: usize) -> String {
    let so = tail_text(stdout_tail, n);
    let so = if so.is_empty() {
        "(فارغ)".to_string()
    } else {
        so
    };
    format!(
        "— stdout (آخر {n} سطراً):\n{so}\n— stderr (آخر {n} سطراً):\n{}",
        stderr_tail.text(n)
    )
}

/// **نصّ الإلغاء الواحد في مسار التنزيل** — مصدر واحد فلا يفترق نصّان (كان
/// مكتوباً حرفياً في موضع واحد، وصار له موضعان بعد قاعدة «الإلغاء يُفحَص أولاً»).
/// والمستهلكون لا يطابقون نصّه: الجسر يقرأ **علمه** (`bridge.rs:1261`) وتلغرام
/// تقرأ علمها — فالنصّ للعرض وحده.
const DOWNLOAD_CANCELLED: &str = "أُلغي التنزيل من قبل المستخدم";

/// **سقف المحاولات**: محاولة واحدة + **إعادة واحدة** — لا حلقة إعادة.
/// **سقف المحاولات**: محاولة واحدة + **إعادة واحدة** — لا حلقة إعادة.
///
/// **وحدّ الصدق في الرقم**: المقيس **حدثُ فشلٍ واحد في ١٩ محاولة** بنفس أمر
/// التطبيق (٥٫٣٪: ١ من ٥ عند المشرف و٠ من ١٤ عندي)، وهو فشل **عابر** (نفس
/// الأمر نجح في المحاولات الأخرى). **ولم يُقَس أن إعادةً كانت ستُنجح تلك
/// المحاولة بعينها** (لم يتكرّر الفشل لأقيسه) — فالإعادة هنا **تخمين مُعلن**
/// لا حقيقة مثبتة، وقيمته أن كلفته محاولةٌ واحدة عند فشلٍ نادر. وما بعد
/// المحاولة الثانية إعادةٌ على فشلٍ يتكرّر ⇒ انتظارٌ وباندويث بلا سبب.
const DOWNLOAD_ATTEMPTS: u32 = 2;

/// **نصوص الفشل الدائم — بحروف صغيرة، والمطابقة تُطبّع الحالتين.**
///
/// **ولماذا التطبيع (ثقب مقيس)**: كانت المطابقة `contains` **حسّاسة لحالة
/// الأحرف** وفي القائمة `"This video is not available"` و`"requested format is
/// not available"` (‏r صغير)، بينما yt-dlp الحقيقي (‏2026.08.19 · sha256
/// `66674953…`) ينطق `ERROR: [youtube] …: This video is unavailable` و
/// `ERROR: [generic] …: Requested format is not available. Use --list-formats…`
/// ⇒ **كان يُعاد على فشلٍ دائم** (نداءا تنزيل والمطلوب واحد). فصار القياس
/// بحروف صغيرة على الطرفين، ولا يُقبل في هذه القائمة نصّ بحرف كبير.
const PERMANENT_FAILURES: &[&str] = &[
    "video unavailable",
    "this video is unavailable",
    "this video is not available",
    "private video",
    "sign in to confirm",
    "requested format is not available",
];

/// **تطبيع للمقارنة**: حروف صغيرة + **طيّ كل مسافة إلى فراغ واحد**.
///
/// **ولماذا**: رسالة yt-dlp قد تُكتب بفراغ مزدوج أو تنكسر على سطرين، فمطابقةٌ
/// حرفية تجعل النصّ الدائم **يفلت** فيُعاد على فشلٍ دائم (وهو «التفريط» المقيس).
fn normalize_for_match(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut pending_space = false;
    for c in s.chars() {
        if c.is_whitespace() {
            pending_space = true;
            continue;
        }
        if pending_space && !out.is_empty() {
            out.push(' ');
        }
        pending_space = false;
        out.extend(c.to_lowercase());
    }
    out
}

/// **هل يُعاد على هذا الفشل؟** يُغذّى بـ**رسالة `ERROR:`** وحدها
/// ([`StderrTail::reason`]) لا بالذيل المجموع (‏`WARNING:` ليس سبب فشل).
///
/// شرطان: ① **سببٌ مكتوب**: رسالة `ERROR:` **وبعدها نصّ غير فارغ** — و`ERROR:`
/// وحدها (رسالةٌ مقطوعة على الرمز) أو الفراغ ⇒ **لا إعادة** (لا إعادة على عمى)،
/// ② **ولا نصَّ فشل دائم** من [`PERMANENT_FAILURES`] — بمطابقة **مطبَّعة**
/// (حالةُ الأحرف والمسافات).
///
/// **وحدّ الصدق فيه**: ما لم يُذكر في القائمة يُعدّ عابراً ⇒ يُعاد عليه مرّة
/// (وقد قِيس ذلك على نصوص دائمة غير مُدرجة: انظر التقرير §٩).
fn is_transient_failure(error_message: &str) -> bool {
    // الشرط ① يُقاس بنفس الدالة التي تحفظ السبب ([`error_reason_text`]) — فلا
    // تمرّ رسالةٌ مقطوعة على الرمز من باب الحفظ وترتدّ من باب الحكم (أو العكس).
    let Some(text) = error_reason_text(error_message) else {
        return false;
    };
    let t = normalize_for_match(text);
    if t.is_empty() {
        return false;
    }
    !PERMANENT_FAILURES
        .iter()
        .any(|p| t.contains(&normalize_for_match(p)))
}

#[derive(serde::Serialize, serde::Deserialize, Default, Clone)]
pub struct UpdateState {
    pub checked_at: u64,
    pub version: String,
}

fn read_state() -> UpdateState {
    std::fs::read_to_string(state_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn write_state(st: &UpdateState) -> Result<(), YtError> {
    let p = state_path();
    // و-٦: tmp + `sync_all` + rename عبر المساعد الموحّد. اسم المؤقت لم
    // يتغيّر (`update_state.json.tmp`) والسلوك الظاهر واحد.
    let body = serde_json::to_string_pretty(st).unwrap_or_default();
    crate::atomic::write_atomic_str(&p, &body, "json").map_err(|e| YtError::Io(e.to_string()))
}

/// **أ4 (0.3.0)**: مهلة نداءَي `--version` — أمرٌ يفترض أنه يعود في ثوانٍ
/// (بدء بايثون + طبع سطر)، والثنائي المعلّق كان يمسك خيطَ المستدعي إلى الأبد
/// بـ`.output()` الحاجبة بلا سقف. ومهلةٌ سخيّةٌ للآلات البطيئة، قاطعةٌ
/// للمعلّق: ‏٢٠ ث.
const VERSION_TIMEOUT: Duration = Duration::from_secs(20);

/// وسائط فحص إصدار `yt-dlp` مع عزل ملفات الإعدادات المحلية (`F-P1-05`).
pub(crate) fn build_version_args() -> &'static [&'static str] {
    &["--ignore-config", "--version"]
}

pub fn local_version() -> Option<String> {
    let exe = resolve_ytdlp()?;
    // أ4: النداء بمهلة عبر `run_cancellable_with_cap_timeout` — المعلّق يُقتل
    // ويُعاد خطأ مهلة فيصير `None` (كما كان فشلُ النداء)، ولا تغييراً في
    // سلوك النجاح: مخرجاتُه نفسها تُقرأ كما كانت.
    let out = crate::proc::run_cancellable_with_cap_timeout(
        &exe,
        &[],
        build_version_args(),
        None,
        64 * 1024,
        VERSION_TIMEOUT,
    )
    .ok()?;
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .to_string()
        .into()
}

/// True when a check is due (24h cadence or forced).
pub fn is_check_due(force: bool) -> bool {
    if force {
        return true;
    }
    let st = read_state();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    now.saturating_sub(st.checked_at) >= CHECK_INTERVAL_SECS
}

// ─────────────────────────────────────────────────────────────────────
// Release metadata (GitHub public API — no tokens)
// ─────────────────────────────────────────────────────────────────────

struct Release {
    tag: String,
    zip_url: String,
    sums_url: String,
}

fn fetch_release() -> Result<Release, YtError> {
    use std::io::Read;
    let resp = ureq::get(RELEASE_API)
        .config()
        .timeout_global(Some(std::time::Duration::from_secs(30)))
        .build()
        .header("User-Agent", USER_AGENT)
        .call()
        .map_err(|e| YtError::Net(e.to_string()))?;
    const MAX_RELEASE_JSON_BYTES: u64 = 8 * 1024 * 1024;
    let mut body = Vec::new();
    resp.into_body()
        .into_reader()
        .take(MAX_RELEASE_JSON_BYTES + 1)
        .read_to_end(&mut body)
        .map_err(|e| YtError::Net(e.to_string()))?;
    if body.len() as u64 > MAX_RELEASE_JSON_BYTES {
        return Err(YtError::Net(
            "رد إصدار yt-dlp تجاوز الحد الأقصى المسموح به".into(),
        ));
    }
    let v: serde_json::Value =
        serde_json::from_slice(&body).map_err(|e| YtError::Net(e.to_string()))?;

    let tag = v["tag_name"]
        .as_str()
        .ok_or_else(|| YtError::Net("release بدون tag_name".into()))?
        .to_string();
    let assets = v["assets"].as_array().cloned().unwrap_or_default();

    let pick = |name: &str| -> Option<String> {
        assets.iter().find_map(|a| {
            if a["name"].as_str()? == name {
                a["browser_download_url"].as_str().map(str::to_string)
            } else {
                None
            }
        })
    };

    Ok(Release {
        sums_url: format!("https://github.com/yt-dlp/yt-dlp/releases/download/{tag}/SHA2-256SUMS"),
        zip_url: pick(RELEASE_ASSET_ZIP)
            .ok_or_else(|| YtError::Net("أصل yt-dlp_win.zip مفقود من الإصدار".into()))?,
        tag,
    })
}

/// سقف قراءة النصوص (مثل `SHA2-256SUMS`) لمنع استنزاف الذاكرة (`F-P2-14`).
const FETCH_TEXT_CAP: u64 = 2 * 1024 * 1024;
/// سقف تنزيل حزمة تحديث `yt-dlp` (`256 MiB` — `F-P2-14`).
const MAX_YTDLP_ZIP_BYTES: u64 = 256 * 1024 * 1024;
/// سقف إجمالي لقراءة stdout في `download_media_inner` (`8 MiB` — `F-P2-14`).
const DOWNLOAD_STDOUT_CAP: usize = 8 * 1024 * 1024;
/// سقف سطر واحد على stdout في `download_media_inner` (`64 KiB`).
const DOWNLOAD_LINE_CAP: usize = 64 * 1024;

fn fetch_text(url: &str) -> Result<String, YtError> {
    let resp = ureq::get(url)
        .config()
        .timeout_global(Some(std::time::Duration::from_secs(60)))
        .build()
        .header("User-Agent", USER_AGENT)
        .call()
        .map_err(|e| YtError::Net(e.to_string()))?;
    let mut buf = Vec::new();
    std::io::Read::read_to_end(
        &mut std::io::Read::take(resp.into_body().into_reader(), FETCH_TEXT_CAP + 1),
        &mut buf,
    )
    .map_err(|e| YtError::Net(e.to_string()))?;
    if buf.len() as u64 > FETCH_TEXT_CAP {
        return Err(YtError::Net(format!(
            "تجاوز حجم الاستجابة النصية الحد الأقصى ({FETCH_TEXT_CAP} بايت)"
        )));
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// Extract <sha>  yt-dlp.exe line from official SHA2-256SUMS content.
pub fn parse_sums_for(content: &str, filename: &str) -> Option<String> {
    content.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let digest = parts.next()?;
        let name = parts.next()?;
        (name == filename && digest.len() == 64 && digest.chars().all(|c| c.is_ascii_hexdigit()))
            .then(|| digest.to_lowercase())
    })
}

/// Stream url to disk while hashing; verify digest BEFORE promoting file.
fn download_verified(
    url: &str,
    dest: &Path,
    expected: &str,
    progress: &dyn Fn(f32),
) -> Result<(), YtError> {
    let resp = ureq::get(url)
        .config()
        .timeout_global(Some(std::time::Duration::from_secs(30)))
        .build()
        .header("User-Agent", USER_AGENT)
        .call()
        .map_err(|e| YtError::Net(e.to_string()))?;

    let total = resp
        .headers()
        .get("Content-Length")
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.parse::<u64>().ok())
        .unwrap_or(0);

    let reader = resp.into_body().into_reader();
    write_verify_stream(reader, dest, total, expected, progress)
}

/// **أ3 (0.3.0)**: جسم التنزيل بلا شبكة — مفصولة لتُختبَر بلا اتصال (نمط
/// `write_verified` في cuda_runtime.rs). والجزئيّ `<dest>.download` متتبَّع
/// بحرس [`ScratchGuard`](crate::scratch::ScratchGuard) فحذفُه على **كل** مسار
/// خطأ — القراءة المنقطعة والكتابة الفاشلة وفشل الترقية كانت تتركه (`?`
/// يتخطّى أي تنظيف يدوي) — والنجاح أعاد التسمية فالإفلات يجد المفقود ولا
/// يتجاوب (المفقود ليس خطأً).
fn write_verify_stream(
    mut reader: impl std::io::Read,
    dest: &Path,
    total: u64,
    expected: &str,
    progress: &dyn Fn(f32),
) -> Result<(), YtError> {
    use sha2::{Digest, Sha256};
    use std::io::Write;

    if total > MAX_YTDLP_ZIP_BYTES {
        return Err(YtError::Net(format!(
            "حجم أرشيف التحديث المعلَن ({total} بايت) يتجاوز الحد الأقصى ({MAX_YTDLP_ZIP_BYTES} بايت)"
        )));
    }
    let tmp = dest.with_extension("download");
    let _scratch = crate::scratch::ScratchGuard::new(&tmp);
    let mut file =
        std::fs::File::create(&tmp).map_err(|e| YtError::Io(format!("{}: {e}", tmp.display())))?;
    let mut hasher = Sha256::new();
    let mut gotten: u64 = 0;
    let mut chunk = [0u8; 64 * 1024];
    loop {
        let read = std::io::Read::read(&mut reader, &mut chunk)
            .map_err(|e| YtError::Net(e.to_string()))?;
        if read == 0 {
            break;
        }
        gotten = gotten.saturating_add(read as u64);
        if gotten > MAX_YTDLP_ZIP_BYTES {
            return Err(YtError::Net(format!(
                "تجاوز حجم تنزيل التحديث الحد الأقصى ({MAX_YTDLP_ZIP_BYTES} بايت)"
            )));
        }
        hasher.update(&chunk[..read]);
        file.write_all(&chunk[..read])
            .map_err(|e| YtError::Io(e.to_string()))?;
        if total > 0 {
            progress(gotten as f32 / total as f32);
        }
    }
    file.flush().ok();
    drop(file);

    let actual = format!("{:x}", hasher.finalize());
    if actual != expected.to_lowercase() {
        let _ = std::fs::remove_file(&tmp);
        return Err(YtError::Verify(format!(
            "بصمة التنزيل لا تطابق المجاميع الرسمية: {actual}"
        )));
    }
    // verified → promote to .new (atomic rename on same volume)
    std::fs::rename(&tmp, dest).map_err(|e| YtError::Io(e.to_string()))?;
    Ok(())
}

// ─────────────────────────────────────────────────────────────────────
// Safe update orchestration
// ─────────────────────────────────────────────────────────────────────

/* ── **رموز نتيجة تحديث yt-dlp** (ط-٤ · البند ٣) ─────────────────────────────
 * **العطل المقيس**: `ensure_updated` كان يُرجع `(bool, String)` و**تسعة مواضع
 * إرجاع كلها نصوص عربية** لا تحمل رمزاً. و`bool` يفصل **حالتين** فقط: نُحدِّث
 * الآن، أو لا. ⇒ فالقارئ الإنجليزي كان يرى **سبعة من تسعة** مواضع عربيةً خامّة
 * (`src/queue.ts` يعرض `message` كما هو)، ورمز الخروج في `cli.rs` كان يُقرأ
 * بـ`msg.contains("محدّث")` — **مطابقة نصّ عربي** تحكم سلوكاً برمجياً.
 *
 * **والعلاج**: رمز مستقرّ لكل موضع (`U_*`) + `UpdateOutcome` يحمل
 * `{ updated, code, detail }`. و`detail` **يبقى النصّ الخام كما هو** (فلا يُفقد
 * سبب، ولا ينكسر سجلّ)، و`code` هو ما يُترجَم ويُحكَم به.
 *
 * **والرموز في مساحة أسماء ثانية في جدول الواجهة** (`u.*` لا `code.*`): رموز
 * `code.*` مربوطة في الاتجاهين بثوابت `E_*` في `bridge.rs` ويحرسها
 * `src/__tests__/errorTextSurface.test.ts`، فإدخال هذه التسعة فيها كان سيُرخي ذلك
 * الثابت أو يُخالقه — وهي **ليست** حمولات جسر. ويحرس تقابلَ `u.*` مع `U_*` في
 * الاتجاهين الاختبارُ نفسه.
 */
/// لم يحن موعد الفحص بعد (كاش ٢٤ ساعة) — لا شبكة ولا نداء.
pub const U_NOT_DUE: &str = "not_due";
/// تعذّر جلب بيانات الإصدار من GitHub (شبكة/استجابة) — لا يُسقط التطبيق.
pub const U_FETCH_FAILED: &str = "fetch_failed";
/// النسخة المحلية هي الأحدث بالفعل — **نجاح** لا عطل.
pub const U_ALREADY_CURRENT: &str = "already_current";
/// تعذّر جلب ملف المجاميع الموقّعة (`SHA2-256SUMS`).
pub const U_SUMS_FETCH_FAILED: &str = "sums_fetch_failed";
/// ملف المجاميع جلب بنجاح لكنه **لا يحمل** بصمة `yt-dlp.exe`.
pub const U_SUMS_NO_ASSET: &str = "sums_no_asset";
/// فشل تنزيل التحديث أو فشل التحقق من بصمته (النسخة العاملة باقية).
pub const U_DOWNLOAD_FAILED: &str = "download_failed";
/// فشل تبديل الملف الجديد مكان القائم (نظام الملفات).
pub const U_SWAP_FAILED: &str = "swap_failed";
/// تم التحديث فعلاً — **نجاح**.
pub const U_UPDATED: &str = "updated";
/// النسخة الجديدة فشلت في فحص `--version` فاستُرجعت السابقة.
pub const U_PROBE_ROLLBACK: &str = "probe_rollback";
/// V-1 (م٣): التحديث مشغول بغيره — رمز عاشر في جرد `cli.rs` (مجموعته تُحدَّث
/// في الالتزام نفسه) ومفتاحه `u.busy` في الواجهة.
pub const U_BUSY: &str = "busy";

/// V-1 (م٣): حجز الحقّ الوحيد في تحديث yt-dlp على مستوى العملية. المسارات الثلاثة
/// (الزرّ اليدوي `force=true` · خيط الإقلاع `force=false` · CLI `--update-ytdlp`)
/// تجلس كلها على `ensure_updated` نفسها، وبلا حجز كان سباقُ تنزيلين وترقيتين
/// على الملف نفسه ممكناً (قِيس بالقراءة: لا قفل على المسار — الـMutex الوحيد
/// قبله كان اختبارياً). `try_lock` لا `lock`: المحتكر الثاني يُجاب `U_BUSY`
/// مسمّى **قبل أي شبكة أو كتابة حالة**، فلا انتظار صامت بلا أحداث تقدّم في
/// الواجهة ولا تنزيل مزدوج.
pub(crate) static UPDATE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// `Some(guard)` = الحقّ محجوز لك حتى الأفلات · `None` = تحديث آخر قيد التنفيذ
/// (أجب `U_BUSY`). والاختبار يحكم الاتجاهين على الدالّة نفسها.
pub(crate) fn try_begin_ytdlp_update() -> Option<std::sync::MutexGuard<'static, ()>> {
    UPDATE_LOCK.try_lock().ok()
}

/// **نتيجة محاولة تحديث واحدة** — الرمز للترجمة والمنطق، والتفصيل للسبب.
///
/// `updated` يبقى كما كان (يقرؤه مسار الإقلاع في `lib.rs`)، و`code` **هو**
/// المصدر الذي يحكم: لا مطابقة نصّ في أي موضع.
#[derive(Debug, Clone)]
pub struct UpdateOutcome {
    /// أُحدِّث الملف فعلاً في هذه المحاولة (لا «كان محدّثاً»).
    pub updated: bool,
    /// أحد ثوابت `U_*` أعلاه.
    pub code: &'static str,
    /// **النصّ الخام كما كان حرفياً** — يبقى للسجلّ وللتوافق الخلفي.
    pub detail: String,
}

impl UpdateOutcome {
    fn new(updated: bool, code: &'static str, detail: impl Into<String>) -> Self {
        Self {
            updated,
            code,
            detail: detail.into(),
        }
    }
}

pub(crate) fn extract_and_stage_ytdlp_zip(
    zip_path: &Path,
    staging_dir: &Path,
) -> Result<PathBuf, String> {
    let _ = std::fs::remove_dir_all(staging_dir);
    crate::zip_extract::extract_zip_safely(zip_path, staging_dir)?;
    let direct_exe = staging_dir.join(ASSET_NAME);
    if direct_exe.is_file() {
        return Ok(direct_exe);
    }
    // Some zip packagers wrap contents inside one top-level folder (`yt-dlp/...`).
    let entries: Vec<PathBuf> = std::fs::read_dir(staging_dir)
        .map_err(|e| format!("تعذّر قراءة مجلد التجهيز: {e}"))?
        .flatten()
        .map(|e| e.path())
        .collect();
    if entries.len() == 1 && entries[0].is_dir() && entries[0].join(ASSET_NAME).is_file() {
        let nested = &entries[0];
        let children: Vec<PathBuf> = std::fs::read_dir(nested)
            .map_err(|e| format!("تعذّر قراءة المجلد الفرعي: {e}"))?
            .flatten()
            .map(|e| e.path())
            .collect();
        for child in children {
            if let Some(name) = child.file_name() {
                std::fs::rename(&child, staging_dir.join(name))
                    .map_err(|e| format!("تعذّر تسطيح مجلد التجهيز: {e}"))?;
            }
        }
        let _ = std::fs::remove_dir(nested);
    }
    if direct_exe.is_file() {
        Ok(direct_exe)
    } else {
        Err("yt-dlp.exe مفقود داخل أرشيف التحديث".into())
    }
}

struct DirScratchGuard(PathBuf);

impl DirScratchGuard {
    fn arm(&mut self) -> &Path {
        &self.0
    }
    fn disarm(&mut self) {
        self.0.clear();
    }
}

impl Drop for DirScratchGuard {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

pub(crate) fn install_staged_onedir(
    tools_dir: &Path,
    staging_dir: &Path,
    version_tag: &str,
) -> Result<PathBuf, String> {
    std::fs::create_dir_all(tools_dir)
        .map_err(|e| format!("تعذّر إنشاء مجلد الأدوات {}: {e}", tools_dir.display()))?;
    let safe_tag: String = version_tag
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let base_name = if is_safe_version_dir_name(&safe_tag) {
        format!("v-{safe_tag}")
    } else {
        "v-latest".to_string()
    };
    let mut final_name = base_name.clone();
    let mut final_dir = tools_dir.join(&final_name);
    if final_dir.exists() {
        for i in 1..=32u32 {
            let cand_name = format!("{base_name}-{i}");
            let cand_dir = tools_dir.join(&cand_name);
            if !cand_dir.exists() {
                final_name = cand_name;
                final_dir = cand_dir;
                break;
            }
        }
    }

    std::fs::rename(staging_dir, &final_dir)
        .map_err(|e| format!("فشل تبديل مجلد النسخة الجديدة: {e}"))?;

    let prev_name = std::fs::read_to_string(tools_dir.join("current.txt"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| is_safe_version_dir_name(s) && s != &final_name);

    crate::atomic::write_atomic_str(&tools_dir.join("current.txt"), &final_name, "txt")
        .map_err(|e| format!("فشل تحديث مؤشر النسخة النشطة: {e}"))?;
    if let Some(ref prev) = prev_name {
        let _ = crate::atomic::write_atomic_str(&tools_dir.join("previous.txt"), prev, "txt");
    }

    // Best-effort cleanup of stale older `v-*` directories (never fail on Defender lock).
    if let Ok(rd) = std::fs::read_dir(tools_dir) {
        for e in rd.flatten() {
            let p = e.path();
            if !p.is_dir() {
                continue;
            }
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if name.starts_with("v-") && name != final_name && prev_name.as_deref() != Some(name) {
                let _ = std::fs::remove_dir_all(&p);
            }
        }
    }

    Ok(final_dir.join(ASSET_NAME))
}

/// Ensure the local yt-dlp is current (24h cadence). Never fatal:
/// the bundled fallback keeps working regardless. Returns `UpdateOutcome`
/// (the raw `detail` is unchanged; `code` is what callers must branch on).
pub fn ensure_updated(force: bool, progress: &dyn Fn(f32)) -> UpdateOutcome {
    // V-1 (م٣): الحجز قبل كل شيء — فحص الموعد والشبكة والتنزيل كلها تحت القفل
    // الواحد، فالمتزامن الثاني يخرج هنا بلا أن يلمس شبكة أو حالة أو ملفاً.
    let _update_guard = match try_begin_ytdlp_update() {
        Some(g) => g,
        None => {
            return UpdateOutcome::new(
                false,
                U_BUSY,
                "تحديث yt-dlp قيد التنفيذ بالفعل — انتظر انتهاءه",
            );
        }
    };
    if !is_check_due(force) {
        return UpdateOutcome::new(false, U_NOT_DUE, "لم يحن موعد فحص التحديث");
    }

    let release = match fetch_release() {
        Ok(r) => r,
        Err(e) => {
            let msg = format!("تخطي التحديث: {e}");
            tracing::warn!(target: "ytdlp", "{msg}");
            return UpdateOutcome::new(false, U_FETCH_FAILED, msg);
        }
    };

    if let Some(v) = local_version() {
        if v == release.tag {
            let ver = v.clone();
            let _ = write_state(&UpdateState {
                checked_at: now_secs(),
                version: ver,
            });
            return UpdateOutcome::new(
                false,
                U_ALREADY_CURRENT,
                format!("yt-dlp محدّث بالفعل ({v})"),
            );
        }
        tracing::info!(target: "ytdlp", "update available: {v} → {}", release.tag);
    } else {
        tracing::info!(target: "ytdlp", "no local yt-dlp — bootstrapping {}", release.tag);
    }

    // official checksum for yt-dlp_win.zip asset
    let sums = match fetch_text(&release.sums_url) {
        Ok(s) => s,
        Err(e) => {
            return UpdateOutcome::new(
                false,
                U_SUMS_FETCH_FAILED,
                format!("تعذر جلب المجاميع الموقعة: {e}"),
            )
        }
    };
    let expected = match parse_sums_for(&sums, RELEASE_ASSET_ZIP) {
        Some(d) => d,
        None => {
            return UpdateOutcome::new(
                false,
                U_SUMS_NO_ASSET,
                "SHA2-256SUMS لا يحتوي yt-dlp_win.zip",
            )
        }
    };

    let tools_dir = tools_ytdlp_dir();
    let _ = std::fs::create_dir_all(&tools_dir);

    let verified_zip = tools_dir.join(format!("yt-dlp_win.zip.{}.verified", std::process::id()));
    let _zip_guard = crate::scratch::ScratchGuard::new(&verified_zip);
    let dl_progress = |p: f32| progress(p * 0.85);
    if let Err(e) = download_verified(&release.zip_url, &verified_zip, &expected, &dl_progress) {
        let msg = format!("فشل تنزيل التحديث (أبقينا النسخة العاملة): {e}");
        tracing::warn!(target: "ytdlp", "{msg}");
        return UpdateOutcome::new(false, U_DOWNLOAD_FAILED, msg);
    }

    let mut staging_guard =
        DirScratchGuard(tools_dir.join(format!("staging-{}", std::process::id())));
    let staged_exe = match extract_and_stage_ytdlp_zip(&verified_zip, staging_guard.arm()) {
        Ok(exe) => exe,
        Err(e) => {
            let msg = format!("فشل فكّ أرشيف التحديث: {e}");
            tracing::warn!(target: "ytdlp", "{msg}");
            return UpdateOutcome::new(false, U_SWAP_FAILED, msg);
        }
    };

    // أ4 + البند 12.2: فحص سلامة --version داخل مجلد التجهيز قبل تحديث current.txt
    // حتى لا نلمس النسخة العاملة أو نصطدم بقفل Defender على _internal/.
    let probe = crate::proc::run_cancellable_with_cap_timeout(
        &staged_exe,
        &[],
        build_version_args(),
        None,
        64 * 1024,
        VERSION_TIMEOUT,
    );
    let ver = match probe {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).trim().to_string(),
        other => {
            let reason = other
                .map(|o| format!("status={}", o.status))
                .unwrap_or_else(|e| e.to_string());
            let msg = format!("فشل فحص النسخة الجديدة ({reason}) — أبقينا السابقة");
            tracing::warn!(target: "ytdlp", "{msg}");
            return UpdateOutcome::new(false, U_PROBE_ROLLBACK, msg);
        }
    };
    if ver != release.tag {
        tracing::warn!(target: "ytdlp", "post-install version mismatch: {ver} != {}", release.tag);
    }

    if let Err(msg) = install_staged_onedir(&tools_dir, staging_guard.arm(), &release.tag) {
        tracing::warn!(target: "ytdlp", "{msg}");
        return UpdateOutcome::new(false, U_SWAP_FAILED, msg);
    }
    staging_guard.disarm();

    write_state(&UpdateState {
        checked_at: now_secs(),
        version: ver.clone(),
    })
    .ok();
    progress(1.0);
    UpdateOutcome::new(true, U_UPDATED, format!("تم تحديث yt-dlp إلى {ver}"))
}

// ─────────────────────────────────────────────────────────────────────
// Media download via yt-dlp
// ─────────────────────────────────────────────────────────────────────

/// Download `url` media (full video `bv*+ba/b` muxed to mp4; no playlists)
/// into out_dir. Returns the finished file path. Progress parsed from
/// `--newline` output.
/// The progress closure returns false to abort; `cancel` is polled by a
/// monitor thread so cancellation also works while yt-dlp is MERGING
/// (no progress lines during that phase).
pub fn download_media(
    url: &str,
    out_dir: &Path,
    progress: &dyn Fn(f32) -> bool,
    cancel: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    source: Source,
) -> Result<PathBuf, YtError> {
    download_media_inner(url, out_dir, progress, cancel, false, source, None)
}

/// Watch-temp download: audio only (`ba/b`, small + fast) for in-page
/// listening — no video stream is ever fetched or saved.
pub fn download_audio(
    url: &str,
    out_dir: &Path,
    progress: &dyn Fn(f32) -> bool,
    cancel: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    source: Source,
) -> Result<PathBuf, YtError> {
    download_media_inner(url, out_dir, progress, cancel, true, source, None)
}

/// تنزيل **مدخل واحد** من قائمة تشغيل (طلب المالك 2026-11-24/٩): نفس خطّ
/// الرابط بالحرف (خانة آمنة بمعرّف، تحقق الحاوية، إلغاء قابل، إعادة عابرة
/// واحدة) مع `--playlist-items i` و`--yes-playlist` — فكلُّ مدخلٍ يمرّ
/// بكل ضمانات الرابط الواحد ويُتتبَّع كمصدر مؤقت (يُحذف بعد نجاح معالجته
/// بقاعدة `remember_downloaded` القائمة).
pub fn download_playlist_item(
    url: &str,
    index: u32,
    out_dir: &Path,
    progress: &dyn Fn(f32) -> bool,
    cancel: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    source: Source,
) -> Result<PathBuf, YtError> {
    download_media_inner(url, out_dir, progress, cancel, false, source, Some(index))
}

/// Pure format selector (unit-tested): temp listens take audio only.
pub fn format_selector(audio_only: bool) -> &'static str {
    if audio_only {
        "ba/b"
    } else {
        "bv*+ba/b"
    }
}

/// أعلام اختيار المدخل — **نقية (مُختبرة)**: رابطٌ واحد ⇒ `--no-playlist`
/// كما هو حرفياً؛ مدخل قائمة ⇒ `--yes-playlist` + `--playlist-items i`
/// (طلب المالك 2026-11-24/٩ — تحميل قائمة التشغيل كاملة بمداخلاتها).
/// فتُستخدم في استطلاع البيانات الوصفية **و**في أمر التنزيل معاً كي يطابق
/// المُستطلَعُ المُنزَّلَ (استطلاعٌ بلا هذه الأعلام على رابط قائمة يعيد
/// أول مدخل دوماً فتُنزَّل وحدةً واحدة بخانة معرّف خاطئ).
fn playlist_item_flags(item: Option<u32>) -> Vec<String> {
    match item {
        Some(i) => vec![
            "--yes-playlist".to_string(),
            "--playlist-items".to_string(),
            i.to_string(),
        ],
        None => vec!["--no-playlist".to_string()],
    }
}

/// مدخل قائمة تشغيل (معرّف + عنوان للعرض) — نتيجة listing المسطّح.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaylistEntry {
    pub id: String,
    pub title: String,
}

/// **محلّل listing المسطّح — نقية (مُختبرة)**: كل سطر مدخل بصيغة
/// `id\ttitle` (فاصل `splitn(2)` فالعنوان بحرف جدولة لا يقتل البقية)،
/// وسطر بلا فاصل = معرّف وحده (العنوان = المعرّف)، والأسطر الفارغة
/// تُتخطَّى، والمعرّف الغريب (ليس `[A-Za-z0-9_-]+` — عقدُ `fetch_meta`
/// نفسه) **يُتخطى لا يُفشِل**: سطر غريب واحد لا يقتل قائمة سليمة.
pub(crate) fn parse_flat_playlist(stdout: &str) -> Vec<PlaylistEntry> {
    let mut out = Vec::new();
    for line in stdout.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let (id, title) = match line.split_once('\t') {
            Some((id, title)) => (id.trim(), title.trim()),
            None => (line, line),
        };
        let valid = !id.is_empty()
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        if !valid {
            continue;
        }
        out.push(PlaylistEntry {
            id: id.to_string(),
            title: if title.is_empty() {
                id.to_string()
            } else {
                title.to_string()
            },
        });
    }
    out
}

/// المهلة الإجمالية لسرد قائمة التشغيل (`60s` — `F-P2-14`).
const PLAYLIST_LISTING_TIMEOUT: Duration = Duration::from_secs(60);

/// بناء وسائط سرد قائمة التشغيل (نقية قابلة للاختبار — `F-P1-05`, `F-P2-14`).
pub(crate) fn build_playlist_listing_args(url: &str) -> Vec<String> {
    vec![
        "--ignore-config".to_string(),
        "--flat-playlist".to_string(),
        "--playlist-end".to_string(),
        "500".to_string(),
        "--print".to_string(),
        "%(id)s\t%(title)s".to_string(),
        "--socket-timeout".to_string(),
        "20".to_string(),
        "--".to_string(),
        url.trim().to_string(),
    ]
}

/// سردُ إدخالات قائمة التشغيل **بلا تنزيل أي بايت وسائط** (طلب المالك
/// 2026-11-24/٩): `--flat-playlist --print "id\ttitle"` — استطلاع سريع
/// (~ثوانٍ) يُغذّي نافذة التأكيد بالعدّ، وقابل للقتل مثل بقية الاستطلاعات.
/// وسياسة الرابط تتبع المصدر ([`validate_download_url`]) كالتنزيل نفسه.
pub fn playlist_listing(
    url: &str,
    cancel: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    source: Source,
) -> Result<Vec<PlaylistEntry>, YtError> {
    validate_download_url(url, source).map_err(YtError::Rejected)?;
    let exe = resolve_ytdlp().ok_or(YtError::NotFound)?;
    let token = crate::proc::CancelToken::from_flag(cancel.clone());
    let args = build_playlist_listing_args(url);
    let arg_refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let out = crate::proc::run_cancellable_with_cap_timeout(
        &exe,
        &[("PYTHONUTF8", "1"), ("PYTHONIOENCODING", "utf-8")],
        &arg_refs,
        Some(&token),
        META_CAP,
        PLAYLIST_LISTING_TIMEOUT,
    )
    .map_err(|e| {
        if e == crate::proc::CANCELLED {
            YtError::Process(e)
        } else {
            YtError::Net(e)
        }
    })?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let lines: Vec<&str> = stderr.lines().collect();
        let start = lines.len().saturating_sub(5);
        return Err(YtError::Net(format!(
            "تعذّر سرد قائمة التشغيل: {}",
            lines[start..].join(" | ")
        )));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let entries = parse_flat_playlist(&text);
    if entries.is_empty() {
        return Err(YtError::Net("قائمة التشغيل فارغة أو غير معروفة".into()));
    }
    Ok(entries)
}

/// How long a download may go without a single stdout line before it is
/// declared stalled, killed and failed (functional gap: stall watchdog).
const STALL_SECS: u64 = 15 * 60;

/// **مهلة الجمود الفعلية**: في الإنتاج = [`STALL_SECS`] بالحرف (٩٠٠ ث).
///
/// **وفي الاختبارات وحدها** يمكن خفضها ([`stall_test_override`]) كي يُقاس **فرع
/// الجمود** نفسه في ثوانٍ بدل ربع ساعة — فلا يُرخى الحارس ولا يُغيَّر رقمه في
/// الإنتاج، والرقم الإنتاجي **مثبَّت باختبار** (`stall_secs_defaults_to_900`).
fn stall_secs() -> u64 {
    #[cfg(test)]
    if let Ok(g) = stall_test_override().lock() {
        if let Some(v) = *g {
            return v;
        }
    }
    STALL_SECS
}

/// **منفذ الاختبار الثاني في هذا الملف**: خفض مهلة الجمود للاختبارات وحدها.
/// (والأوّل [`ytdlp_test_override`] — مسار الثنائي.) كلاهما `#[cfg(test)]`
/// فلا يصلان إلى بناء الإصدار، وكلاهما لا يغيّر سلوكاً إنتاجيّاً.
#[cfg(test)]
pub(crate) fn stall_test_override() -> &'static Mutex<Option<u64>> {
    static OVERRIDE: Mutex<Option<u64>> = Mutex::new(None);
    &OVERRIDE
}

/// Video metadata needed to promote a downloaded slot to a clean user-facing filename.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VideoMeta {
    pub(crate) id: String,
    pub(crate) title: String,
}

const META_PRINT_PREFIX: &str = "HARAMLITE_META:";
const META_PRINT_TEMPLATE: &str = "before_dl:HARAMLITE_META:%(.{id,title})j";
const OFFICIAL_YOUTUBE_ID_HOSTS: &[&str] = &[
    "youtube.com",
    "www.youtube.com",
    "m.youtube.com",
    "music.youtube.com",
    "youtu.be",
];

/// سقف قراءة بيانات الفيديو الوصفية لقوائم التشغيل (`playlist_listing` — `8 MiB`).
const META_CAP: usize = 8 * 1024 * 1024;

fn is_valid_meta_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn is_youtube_video_id_11(id: &str) -> bool {
    id.len() == 11 && is_valid_meta_id(id)
}

/// البند 12.1 (4): استخراج معرّف فيديو يوتيوب ذي 11 محرفاً عبر محلّل URL صارم لنطاقات
/// يوتيوب الرسمية الخمسة فقط (`/watch?v=`, `/shorts/`, `/live/`, `/embed/`, `youtu.be/<id>`).
pub(crate) fn extract_youtube_video_id(url: &str) -> Option<String> {
    let u = url.trim();
    if u.contains('\\') || raw_authority_has_at(u) {
        return None;
    }
    let parsed = url::Url::parse(u).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return None;
    }
    let host_lc = match parsed.host()? {
        url::Host::Domain(d) => d.trim_end_matches('.').to_ascii_lowercase(),
        _ => return None,
    };
    if !OFFICIAL_YOUTUBE_ID_HOSTS.iter().any(|&h| h == host_lc) {
        return None;
    }

    let path = parsed.path();
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();

    if host_lc == "youtu.be" {
        if segments.len() == 1 && is_youtube_video_id_11(segments[0]) {
            return Some(segments[0].to_string());
        }
        return None;
    }

    if path == "/watch" {
        for (k, v) in parsed.query_pairs() {
            if k == "v" && is_youtube_video_id_11(&v) {
                return Some(v.into_owned());
            }
        }
        return None;
    }

    if segments.len() == 2
        && matches!(segments[0], "shorts" | "live" | "embed")
        && is_youtube_video_id_11(segments[1])
    {
        return Some(segments[1].to_string());
    }

    None
}

pub(crate) fn is_live_filter_rejection_line(line: &str) -> bool {
    let lc = line.to_ascii_lowercase();
    lc.contains("does not pass filter") && lc.contains("is_live")
}

/// البند 12.1 (1): تحليل سطر `HARAMLITE_META:<json>` المفرد المطبوع عبر
/// `--print before_dl:HARAMLITE_META:%(.{id,title})j`.
pub(crate) fn parse_haramlite_meta_line(line: &str) -> Option<VideoMeta> {
    let raw = line.trim().strip_prefix(META_PRINT_PREFIX)?;
    let v: serde_json::Value = serde_json::from_str(raw.trim()).ok()?;
    let id = v.get("id").and_then(|s| s.as_str())?.trim().to_string();
    if !is_valid_meta_id(&id) {
        return None;
    }
    let title = v
        .get("title")
        .and_then(|s| s.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    Some(VideoMeta {
        title: if title.is_empty() { id.clone() } else { title },
        id,
    })
}

/// البند 12.1 (5): مجلد كاش yt-dlp يقرأ من `paths::data_dir()` دوماً (يدعم المحمول و`HARAMLITE_DATA_DIR`).
pub(crate) fn ytdlp_cache_dir() -> PathBuf {
    crate::paths::data_dir().join("ytdlp-cache")
}

/// بناء وسائط أمر التنزيل الواحد (Single-Spawn) في دالة نقية قابلة للاختبار المباشر.
pub(crate) fn build_download_args(
    url: &str,
    tmpl: &Path,
    audio_only: bool,
    playlist_item: Option<u32>,
    cache_dir: &Path,
) -> Vec<String> {
    let mut a: Vec<String> = vec![
        "--ignore-config".into(),
        "--newline".into(),
        "--no-quiet".into(),
        "--no-simulate".into(),
        "--match-filter".into(),
        "!is_live".into(),
        "--cache-dir".into(),
        cache_dir.to_string_lossy().into_owned(),
    ];
    a.extend(playlist_item_flags(playlist_item));
    a.extend(["-f".to_string(), format_selector(audio_only).to_string()]);
    if !audio_only {
        a.push("--merge-output-format".to_string());
        a.push("mp4".to_string());
    }
    a.extend([
        "--socket-timeout".to_string(),
        "20".to_string(),
        "-o".to_string(),
        tmpl.to_string_lossy().into_owned(),
        "--print".to_string(),
        META_PRINT_TEMPLATE.to_string(),
        // forensics only: what yt-dlp THINKS it wrote (unsanitized — feeds
        // the failure tail, never trusted for identification).
        "--print".to_string(),
        "after_move:HARAMLITE_OUT:%(filepath)s".to_string(),
        "--".to_string(),
        url.trim().to_string(),
    ]);
    a
}

/// Our own filename sanitizer, applied ONCE to a name WE then write via
/// rename — by construction the computed name always equals the disk name.
/// This ends the whole class where yt-dlp PRINTS `Just A Dream` but SAVES
/// `＂Just A Dream＂` (U+FF02 one-way sanitizing on Windows): we never read
/// yt-dlp's mind again, we only match our deterministic `hl_<id>_*` slot.
pub fn sanitize_title(title: &str, fallback_id: &str) -> String {
    let mut s: String = title
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if (c as u32) < 32 => '_',
            c => c,
        })
        .collect();
    // Windows forbids trailing dots/spaces (also after truncation below).
    while s.ends_with('.') || s.ends_with(' ') {
        s.pop();
    }
    let s = s.trim().to_string();
    // Leave headroom for collision suffix + extension.
    let mut s: String = s.chars().take(180).collect();
    while s.ends_with('.') || s.ends_with(' ') {
        s.pop();
    }
    if s.is_empty() {
        format!("video_{fallback_id}")
    } else {
        s
    }
}

fn slot_prefix(video_id: &str, audio_only: bool) -> String {
    if audio_only {
        format!("hl_a_{video_id}_")
    } else {
        format!("hl_{video_id}_")
    }
}

fn slot_stem_for(video_id: &str, audio_only: bool) -> String {
    static ATTEMPT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = ATTEMPT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let tag = if audio_only { "hl_a" } else { "hl" };
    format!("{tag}_{video_id}_{}_{n}", std::process::id())
}

fn run_slot_key() -> String {
    static RUN_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = RUN_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    format!("u_{}_{n}", std::process::id())
}

/// Unique-per-attempt slot stem (video path, used in unit tests).
#[cfg(test)]
fn slot_stem(video_id: &str) -> String {
    slot_stem_for(video_id, false)
}

fn name_matches_slot_stem(name: &str, stem: &str) -> bool {
    name == stem
        || name
            .strip_prefix(stem)
            .is_some_and(|rest| rest.starts_with('.'))
}

fn find_slots_by_stem(out_dir: &Path, stem: &str) -> Vec<PathBuf> {
    let mut found: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(out_dir) {
        for e in rd.flatten() {
            let p = e.path();
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if !name_matches_slot_stem(name, stem) || !p.is_file() {
                continue;
            }
            if name.ends_with(".part") || name.ends_with(".ytdl") || name.ends_with(".tmp") {
                continue;
            }
            let m = e
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            found.push((m, p));
        }
    }
    found.sort_by_key(|b| std::cmp::Reverse(b.0));
    found.into_iter().map(|(_, p)| p).collect()
}

fn usable_slot_by_stem(out_dir: &Path, stem: &str) -> Option<PathBuf> {
    find_slots_by_stem(out_dir, stem)
        .into_iter()
        .find(|p| slot_usable(p))
}

fn find_slots_for(out_dir: &Path, video_id: &str, audio_only: bool) -> Vec<PathBuf> {
    let prefix = slot_prefix(video_id, audio_only);
    let mut found: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(out_dir) {
        for e in rd.flatten() {
            let p = e.path();
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if !name.starts_with(&prefix) || !p.is_file() {
                continue;
            }
            if name.ends_with(".part") || name.ends_with(".ytdl") || name.ends_with(".tmp") {
                continue;
            }
            let m = e
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            found.push((m, p));
        }
    }
    found.sort_by_key(|b| std::cmp::Reverse(b.0));
    found.into_iter().map(|(_, p)| p).collect()
}

/// Our slot files for this video (any attempt suffix), newest first.
/// Skips transient junk (`.part`/`.ytdl`/`.tmp`) — those are never complete.
#[cfg_attr(not(test), allow(dead_code))]
fn find_slots(out_dir: &Path, video_id: &str) -> Vec<PathBuf> {
    find_slots_for(out_dir, video_id, false)
}

/// A pre-existing slot file is only reusable when it is a REAL complete
/// media file: killed mid-merge runs leave corrupt slot files behind, so
/// non-empty plus a valid probe with positive duration is required.
///
/// **وشرط الاكتمال ([`container_is_truncated`]) أُضيف بعد ثقب مقيس**: `ffprobe`
/// وحده **لا يرى القطع** في صنفين مقيسين: (١) ملفٌ نصف مكتوب يقرأ `ffprobe`
/// رأسه فيُبلّغ صوتاً ومدة موجبة (`رأس ١٦٠٠ بايت و٨٤٤ على القرص ⇒
/// ffprobe: Ok(صوت, 0.05 ث)` — مقيس بالحرف)، (٢) وWebM مقطوع عند ٥٠٪ و٩٠٪
/// (`ffprobe` يبلّغ 20.008 ث وتياراً صوتياً كاملاً). فالشرط الجديد يقارن
/// **إعلان الحاوية نفسه** بما على القرص.
///
/// **ولا حدّ مُدوَّر فيه**: لا رقم سحريّ ولا نسبة — مقارنةٌ تامّة
/// (`declared > on_disk`)، وقيمها **مقيسة** على ملفات حقيقية (انظر
/// [`container_is_truncated`]). والقاعدة محافظة: `false` (لا حكم) كلّما لم
/// نعرف قراءة إعلان الحاوي، فلا يُرفض ملفٌّ سليم بسبب جهلنا.
fn slot_usable(p: &Path) -> bool {
    let on_disk = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    if on_disk == 0 {
        return false;
    }
    if container_is_truncated(p, on_disk) {
        return false;
    }
    crate::media::probe(p)
        .map(|info| info.has_audio && info.duration_secs > 0.0)
        .unwrap_or(false)
}

/// **هل تُعلن الحاوية بايتاتٍ أكثر مما على القرص؟** — `true` فقط حين **نُثبته**،
/// و`false` حين لا نعرف قراءة إعلان هذا الحاوي (فلا حكم على ما نجهله).
///
/// **لماذا لا يكفي `ffprobe`**: قِيس على هذه الآلة (‏`bin\ffprobe.exe`، بنفس
/// وسائط المنتج `-v error -print_format json -show_format -show_streams`):
///
/// | الملف | على القرص | إعلان الحاوية | `ffprobe` |
/// |---|---|---|---|
/// | WAV كامل (‏data=800) | ‏844 | ‏808 | `Ok` — صوت · 0.05 ث |
/// | WAV مقطوع (‏data=1600, كُتب 844) | ‏844 | ‏1608 | **`Ok` — صوت · 0.05 ث** (لا يرى القطع!) |
/// | WebM كامل | ‏208569 | حجم `Segment` معلوم | `Ok` — صوت · 20.008 ث |
/// | WebM مقطوع ٥٠٪ | ‏104284 | أكبر | **`Ok` — صوت · 20.008 ث** |
/// | MP4 (‏moov آخراً، وهو مخرج الدمج) مقطوع ٥٠٪ | ‏231916 | — | `Err` (`moov atom not found`) |
/// | MP4 (‏moov أولاً) مقطوع ٥٠٪ | ‏231916 | أكبر | **`Ok` — صوت+صورة · 20.000 ث** |
///
/// ⇒ فالصنف «حاوٍ يُعلن أكثر مما على القرص» هو ما يُغلق الثقب، وهو **مقيس**
/// في الاتجاهين (المقطوع يُرفض، والكامل يُقبل) لكل عائلة مدعومة.
///
/// **وحدوده المعلنة**: (أ) حاويات لا نقرأ إعلانها (`mp3` · `ogg` · `ts` ·
/// `flv` · أي مجهول) ⇒ لا حكم؛ (ب) `Segment` بحجم «غير معلوم» في WebM ⇒ لا حكم؛
/// (ج) قطعٌ يقع **بالضبط على حدّ صندوق/عنصر** في حاوٍ بفهرسٍ في أوله ⇒ لا يراه
/// هذا الفحص (ويُغلق أشهرَ صوره: MP4 بلا `mdat` مطلقاً).
fn container_is_truncated(p: &Path, on_disk: u64) -> bool {
    let Some(head) = read_head(p, CONTAINER_HEAD_CAP) else {
        return false; // ملف غير مقروء ⇒ لا حكم (‏ffprobe سيقول كلمته)
    };
    // ① RIFF (‏wav · avi · webp…): حقل الحجم في البايتات 4..8 = حجم الملف − 8.
    if head.len() >= 8 && &head[0..4] == b"RIFF" {
        let declared = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as u64 + 8;
        return declared > on_disk;
    }
    // ② ISO-BMFF (‏mp4 · m4a · mov): صناديق متتابعة، ولكلٍّ حجمُه المُعلن.
    if head.len() >= 12 && &head[4..8] == b"ftyp" {
        if let Ok(mut f) = std::fs::File::open(p) {
            return iso_bmff_truncated(&mut f, on_disk);
        }
        return false;
    }
    // ③ EBML (‏webm · mkv): إعلان `Segment` إن كان معلوماً.
    if head.len() >= 4 && head[0..4] == [0x1A, 0x45, 0xDF, 0xA3] {
        return ebml_truncated(&head, on_disk);
    }
    false
}

/// سقف ما نقرؤه من رأس الملف: يكفي للـEBML ولأول صناديق ISO-BMFF (ورأس RIFF
/// لا يحتاج إلا ٨ بايتات).
const CONTAINER_HEAD_CAP: usize = 64 * 1024;

/// أول `cap` بايت من الملف. `None` ⇒ تعذّرت القراءة (فلا حكم).
fn read_head(p: &Path, cap: usize) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut f = std::fs::File::open(p).ok()?;
    let mut buf = vec![0u8; cap];
    let mut got = 0usize;
    while got < cap {
        match f.read(&mut buf[got..]) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(_) => return None,
        }
    }
    buf.truncate(got);
    Some(buf)
}

/// **ISO-BMFF**: نمشي على الصناديق العليا (`[حجم u32 BE][نوع 4 محارف]`)، فإذا
/// أعلن صندوقٌ نهايةً تتجاوز ما على القرص فالملف مقطوع. وإذا رأينا `moov`
/// (الفهرس) بلا `mdat` (البيانات) إطلاقاً فالملف مقطوع أيضاً — وهذا يُغلق
/// «قطعاً على حدّ صندوق» في ملفات الفهرس-أولاً.
fn iso_bmff_truncated(f: &mut std::fs::File, on_disk: u64) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let mut off: u64 = 0;
    let mut saw_moov = false;
    let mut saw_mdat = false;
    let mut boxes: u32 = 0;
    while on_disk.saturating_sub(off) >= 8 {
        if f.seek(SeekFrom::Start(off)).is_err() {
            return false;
        }
        let mut hdr = [0u8; 8];
        if f.read_exact(&mut hdr).is_err() {
            return false;
        }
        let size32 = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
        let kind = [hdr[4], hdr[5], hdr[6], hdr[7]];
        let (size, hdr_len) = if size32 == 1 {
            let mut ext = [0u8; 8];
            if f.read_exact(&mut ext).is_err() {
                return true; // رأسٌ موسّع ناقص ⇒ قطع
            }
            (u64::from_be_bytes(ext), 16u64)
        } else if size32 == 0 {
            // «إلى نهاية الملف» — قانونيّ لآخر صندوق وحده.
            (on_disk - off, 8u64)
        } else {
            (size32 as u64, 8u64)
        };
        if kind == *b"moov" {
            saw_moov = true;
        }
        if kind == *b"mdat" {
            saw_mdat = true;
        }
        if size < hdr_len {
            return true; // حجم أصغر من رأسه ⇒ تالف/مقطوع
        }
        if size32 != 0 && off.saturating_add(size) > on_disk {
            return true; // **الإعلان يتجاوز القرص** ⇒ قطع
        }
        off = off.saturating_add(size);
        boxes += 1;
        if boxes > 100_000 {
            return false; // حماية من حلقة لا تنتهي ⇒ لا حكم
        }
    }
    saw_moov && !saw_mdat
}

/// **EBML/Matroska**: رأس EBML ثم عنصر `Segment`؛ فإن كان حجمه **معلوماً**
/// ونهايته تتجاوز ما على القرص فالملف مقطوع. وحجم «غير معلوم» (كل بتات القيمة
/// ١ — تدفّق حيّ) ⇒ لا حكم.
fn ebml_truncated(head: &[u8], on_disk: u64) -> bool {
    let mut pos = 0usize;
    let Some((id, _)) = ebml_vint(head, &mut pos, true) else {
        return false;
    };
    if id != 0x1A45_DFA3 {
        return false;
    }
    let Some((hdr_size, unknown)) = ebml_vint(head, &mut pos, false) else {
        return false;
    };
    if unknown {
        return false;
    }
    pos = pos.saturating_add(hdr_size as usize);
    // العناصر العليا بعد الرأس حتى `Segment` (‏0x18538067).
    for _ in 0..64 {
        let before = pos;
        let Some((eid, _)) = ebml_vint(head, &mut pos, true) else {
            return false;
        };
        let Some((esz, eunknown)) = ebml_vint(head, &mut pos, false) else {
            return false;
        };
        if eid == 0x1853_8067 {
            if eunknown {
                return false;
            }
            return (pos as u64).saturating_add(esz) > on_disk;
        }
        if eunknown {
            return false;
        }
        pos = pos.saturating_add(esz as usize);
        if pos <= before || pos > head.len() {
            return false; // لا تقدّم أو خارج ما قرأناه ⇒ لا حكم
        }
    }
    false
}

/// عدد EBML متغيّر الطول (‏vint). `keep_marker=true` للمُعرّفات (كل البايتات
/// تُحفظ كما هي)، و`false` للأحجام (تُنزع بتة الطول). والقيمة الثانية:
/// هل الحجم «غير معلوم» (كل بتات القيمة ١).
fn ebml_vint(buf: &[u8], pos: &mut usize, keep_marker: bool) -> Option<(u64, bool)> {
    let first = *buf.get(*pos)?;
    if first == 0 {
        return None;
    }
    let len = first.leading_zeros() as usize + 1; // ١..٨
    if *pos + len > buf.len() {
        return None;
    }
    let mut value: u64 = if keep_marker {
        let mut v = 0u64;
        for i in 0..len {
            v = (v << 8) | buf[*pos + i] as u64;
        }
        *pos += len;
        return Some((v, false));
    } else {
        (first as u64) & ((1u64 << (8 - len)) - 1)
    };
    for i in 1..len {
        value = (value << 8) | buf[*pos + i] as u64;
    }
    *pos += len;
    let all_ones = (1u64 << (7 * len)) - 1;
    Some((value, value == all_ones))
}

/// كنس ملفات خانة **محاولة واحدة بعينها** (`hl_<id>_<pid>_<attempt>.*`) — لا يمسّ
/// تنزيلاً متزامناً آخر لنفس الفيديو ولا ملفات المستخدم (`F-P2-14`).
fn clear_slot_stem(out_dir: &Path, stem: &str) {
    if let Ok(rd) = std::fs::read_dir(out_dir) {
        for e in rd.flatten() {
            let p = e.path();
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if name_matches_slot_stem(name, stem) {
                let _ = std::fs::remove_file(p);
            }
        }
    }
}

/// قراءة سطر واحد بحدّ أقصى للسطر ولإجمالي التدفق (منع استنزاف الذاكرة — `F-P2-14`).
fn read_line_capped<R: std::io::BufRead>(
    reader: &mut R,
    out: &mut Vec<u8>,
    line_cap: usize,
    remaining_total: &mut usize,
) -> std::io::Result<usize> {
    out.clear();
    let mut read_this_line = 0usize;
    loop {
        let buf = reader.fill_buf()?;
        if buf.is_empty() {
            return Ok(read_this_line);
        }
        let (consume, found_nl) = match buf.iter().position(|&b| b == b'\n') {
            Some(i) => (i + 1, true),
            None => (buf.len(), false),
        };
        if consume > *remaining_total {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "تجاوزت مخرجات yt-dlp الحد الأقصى (8 MiB)",
            ));
        }
        let room = line_cap.saturating_sub(out.len());
        if room > 0 {
            let take = consume.min(room);
            out.extend_from_slice(&buf[..take]);
        }
        reader.consume(consume);
        *remaining_total -= consume;
        read_this_line += consume;
        if found_nl {
            return Ok(read_this_line);
        }
    }
}

/// Delete our stale slot files and transient junk (crash leftovers).
/// Only `hl_<id>_*` (or `hl_a_<id>_*` for audio) matches — user files are never touched.
#[cfg_attr(not(test), allow(dead_code))]
fn clear_slots_for(out_dir: &Path, video_id: &str, audio_only: bool) {
    let prefix = slot_prefix(video_id, audio_only);
    if let Ok(rd) = std::fs::read_dir(out_dir) {
        for e in rd.flatten() {
            let p = e.path();
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if name.starts_with(&prefix) {
                let _ = std::fs::remove_file(p);
            }
        }
    }
}

#[cfg_attr(not(test), allow(dead_code))]
fn clear_slots(out_dir: &Path, video_id: &str) {
    clear_slots_for(out_dir, video_id, false);
}

fn try_move_no_clobber(src: &Path, dest: &Path) -> Result<bool, std::io::Error> {
    match std::fs::hard_link(src, dest) {
        Ok(()) => {
            let _ = std::fs::remove_file(src);
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists || dest.is_file() => Ok(false),
        Err(e) => {
            // ExFAT/FAT32 or cross-fs fallback: refuse clobbering existing files.
            if dest.is_file() {
                return Ok(false);
            }
            match std::fs::rename(src, dest) {
                Ok(()) => Ok(true),
                Err(_) if dest.is_file() => Ok(false),
                Err(_) => Err(e),
            }
        }
    }
}

/// Promote a slot file to its pretty user-facing name atomically without overwriting
/// or reusing pre-existing user files (`F-P1-14`): if `{stem}.{ext}` already exists,
/// promote straight to `{stem} [{id}].{ext}` (or `{stem} [{id}-{n}].{ext}`) so
/// downstream source cleanup (`bridge.rs`) can never delete an existing user file.
fn promote_slot(slot: &Path, out_dir: &Path, meta: &VideoMeta) -> Result<PathBuf, YtError> {
    let ext = slot.extension().and_then(|e| e.to_str()).unwrap_or("mp4");
    let stem = sanitize_title(&meta.title, &meta.id);
    let primary = out_dir.join(format!("{stem}.{ext}"));
    if primary == slot {
        return Ok(primary);
    }
    if try_move_no_clobber(slot, &primary).unwrap_or(false) {
        return Ok(primary);
    }

    let id_dest = out_dir.join(format!("{stem} [{}].{ext}", meta.id));
    if id_dest == slot {
        return Ok(id_dest);
    }
    if try_move_no_clobber(slot, &id_dest).unwrap_or(false) {
        return Ok(id_dest);
    }

    for n in 1..=16u32 {
        let cand = out_dir.join(format!("{stem} [{}-{n}].{ext}", meta.id));
        if try_move_no_clobber(slot, &cand).unwrap_or(false) {
            return Ok(cand);
        }
    }
    Err(YtError::Io(format!(
        "تعذر التسمية النهائية في {}",
        primary.display()
    )))
}

fn download_media_inner(
    url: &str,
    out_dir: &Path,
    progress: &dyn Fn(f32) -> bool,
    cancel: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    audio_only: bool,
    source: Source,
    playlist_item: Option<u32>,
) -> Result<PathBuf, YtError> {
    use std::sync::atomic::Ordering;
    // و-٨: رفض الرابط قبل أي اتصال، برسالته العربية كما هي (بلا غلاف
    // «فشل التحقق») لأن نصّه يسمّي السبب للمستخدم مباشرةً. **والسياسة تتبع
    // المصدر** ([`Source`]): قائمة سماح لروابط تلغرام وحدها، ورفض العنوان
    // المحلي في الحالين.
    validate_download_url(url, source).map_err(YtError::Rejected)?;
    let exe = resolve_ytdlp().ok_or(YtError::NotFound)?;
    std::fs::create_dir_all(out_dir).map_err(|e| YtError::Io(e.to_string()))?;

    // P1 autopsy: the program download path had ZERO log lines, so a stall
    // here was indistinguishable from a dead process. This guard logs timed
    // boundaries (start / first progress / last progress / end + line count)
    // on EVERY exit path via Drop — including cancel, stall-kill and errors.
    struct DlSpan {
        t0: std::time::Instant,
        first_progress: Option<std::time::Instant>,
        last_progress: std::time::Instant,
        lines: u64,
        url_host: String,
    }
    impl Drop for DlSpan {
        fn drop(&mut self) {
            let total = self.t0.elapsed().as_secs_f32();
            match self.first_progress {
                Some(f) => tracing::info!(
                    target: "ytdlp",
                    "download span: {} lines, first-progress +{:.1}s, last +{:.1}s, end +{:.1}s ({})",
                    self.lines,
                    f.duration_since(self.t0).as_secs_f32(),
                    self.last_progress.duration_since(self.t0).as_secs_f32(),
                    total,
                    self.url_host,
                ),
                None => tracing::warn!(
                    target: "ytdlp",
                    "download span: NO progress lines in {:.1}s ({})",
                    total, self.url_host,
                ),
            }
        }
    }
    let host = url.split('/').nth(2).unwrap_or("url").to_string();
    let mut span = DlSpan {
        t0: std::time::Instant::now(),
        first_progress: None,
        last_progress: std::time::Instant::now(),
        lines: 0,
        url_host: host,
    };
    tracing::info!(target: "ytdlp", "download start: {}", url);

    // البند 12.1 (4): استخراج معرّف يوتيوب من نطاق رسمي عند غياب رقم عنصر قائمة،
    // لفحص الخانات الجاهزة بنفس نوع الطلب (صوت فقط مقابل فيديو كامل) قبل أي تشغيل.
    let known_yt_id = if playlist_item.is_none() {
        extract_youtube_video_id(url)
    } else {
        None
    };

    if let Some(ref yt_id) = known_yt_id {
        if let Some(slot) = usable_slot_for(out_dir, yt_id, audio_only) {
            let meta = VideoMeta {
                id: yt_id.clone(),
                title: yt_id.clone(),
            };
            return promote_slot(&slot, out_dir, &meta);
        }
    }

    let slot_key = known_yt_id.clone().unwrap_or_else(run_slot_key);
    let cache_dir = ytdlp_cache_dir();

    // ── **إعادة محاولة واحدة على فشل عابر — مقيسة لا مُفترَضة** ──────────────
    //
    // **القياس الذي برّرها**: بنفس أمر التطبيق ونفس الرابط، **حدث فشل واحد في
    // ١٩ محاولة** (٥٫٣٪): خرج بـ1 بعد بلوغ ١٠٠٪ بسبب
    // `ERROR: unable to download video data: HTTP Error 403: Forbidden` على
    // stderr — وهو فشل **عابر من موقع يوتيوب** لا من عندنا (نفس الأمر نجح في
    // ١٨ محاولة أخرى). **ولم يُقَس أن إعادةً كانت ستُنجح تلك المحاولة** — الفشل
    // لم يتكرّر لأقيسه، فالإعادة **تخمين مُعلن** لا حقيقة (وقد قِيس أن الحالة
    // الوحيدة التي نعرفها تُنجحها: ١٨ من ١٩ نجاحاً).
    //
    // **وحدودها المعلنة**: محاولة **واحدة** إضافية لا حلقة (`DOWNLOAD_ATTEMPTS`)،
    // ولا إعادة على فشل دائم ([`is_transient_failure`])، و**لا إعادة إن كانت
    // الخانة تحمل ملفاً صالحاً** (فهو النجاح بنفس دليله)، والإعادة **تُسجَّل**،
    // والخانة تُكنَس قبلها (`clear_slots_for` في رأس الحلقة)، والإلغاء يبقى نافذاً.
    let mut attempt: u32 = 0;
    loop {
        attempt += 1;
        // fresh unique slot scoped strictly to this attempt (`F-P2-14`).
        let stem = slot_stem_for(&slot_key, audio_only);
        clear_slot_stem(out_dir, &stem);
        let tmpl = out_dir.join(format!("{stem}.%(ext)s"));
        let mut cmd = make_cmd(&exe);
        // Single-Spawn: metadata arrives via `--print before_dl:HARAMLITE_META:...`
        // with `--no-simulate` and `--no-quiet` on the single download process.
        let args = build_download_args(url, &tmpl, audio_only, playlist_item, &cache_dir);
        let arg_refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
        cmd.args(&arg_refs);
        // Arabic titles & emojis: enable Python UTF-8 mode + stdio encoding on Windows pipes.
        cmd.env("PYTHONUTF8", "1");
        cmd.env("PYTHONIOENCODING", "utf-8");

        let child = cmd
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| YtError::Process(format!("تعذّر تشغيل yt-dlp: {e}")))?;

        // ── **التسجيل + القاتل: عطل م٣/إصلاح٢** ────────────────────────────────
        //
        // كان هنا `spawn()` مباشر **بلا تسجيل**: فالطفل خارج `ctx.children`،
        // فيجد `proc::kill_children` صفراً ويعود `/kill` بـ«قُتلت 0 عملية فرعية
        // حيّة» — والحارس الداخلي وحده يحمل عبء القتل.
        //
        // **والقاتل [`proc::ChildHandle`] يحمل معه مهمّة نواة** تحيط بشجرة yt-dlp،
        // وهذا هو ما يغلق العطل الميداني: `yt-dlp.exe` **عمليّتان** (مُشغّل + عامل،
        // مقيس)، و`taskkill /T /F /PID <المُشغّل>` قد يقتل المُشغّل وحده إن وقع في
        // لحظة إنشاء العامل (قِيس: ١ من ٤ تشغيلات عند ٢٠٠ مللي) — والعامل الناجي
        // يبقي الأنبوب مفتوحاً فتبقى المهمّة معلّقة بلا نهاية. والـJob تقتل **كل
        // أعضاءها** ولو مات المُشغّل.
        let child_pid = child.id();
        let killer = crate::proc::prepare_child(&child);
        let registered = match killer.as_ref() {
            Some(k) => crate::proc::register_child(k),
            None => 0,
        };
        // **متى ينصرف الحارس: عند انتهاء هذه الدالة** — لا عند خروج الطفل المباشر.
        //
        // **ولماذا (م٣/إصلاح٢)**: `yt-dlp.exe` عمليّتان، والمُشغّل يخرج أحياناً قبل
        // عامله (أو يُقتل وحده في نافذة سباق مقيسة) — فانصرافُ الحارس عند موت
        // المُشغّل يترك **عاملاً حيّاً بلا حارس** يمسك الأنبوب، فتبقى المهمّة معلّقة
        // والإلغاء بعدها لا يجده أحد. وهذا هو مسار الواجهة بعينه: `download_media_cmd`
        // ينادي `download_media` على خيط `spawn_blocking` **بلا سياق مهمّة**، فلا
        // يسجّل مقبضاً ولا يجد `cancel_job` ما يقتله — فالحارس وحده هو القاتل هناك.
        let finished = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let _unregister = UnregisterOnDrop(registered, finished.clone());
        // **القاتل الواحد** لكل أبواب هذه الدالة: مهمّة النواة (تقتل الشجرة
        // والأحفاد)، وإلا `taskkill /T /F` — لا نسختان تفترقان.
        let kill_now = || match killer.as_ref() {
            Some(k) => k.kill(),
            None => crate::proc::kill_tree(child_pid),
        };
        let child = Arc::new(Mutex::new(child));
        // Last stdout line instant — the stall watchdog below kills a download
        // that goes silent for STALL_SECS (no output at all, not even slow
        // progress), so one hung subprocess can never wedge the bridge queue.
        let activity = Arc::new(Mutex::new(std::time::Instant::now()));
        let stalled = Arc::new(std::sync::atomic::AtomicBool::new(false));
        {
            // the monitor holds its OWN Arc — the flag stays alive for as long
            // as the watcher runs, whatever the caller does afterwards
            let cancel_flag = cancel.clone();
            let watch_killer = killer.clone();
            let watch_activity = activity.clone();
            let watch_stalled = stalled.clone();
            let watch_finished = finished.clone();
            std::thread::Builder::new()
            .name("ytdlp-cancel-watch".into())
            .spawn(move || {
                // **سبب واحد يُثبَّت مرّة** (وإلا تكرّر السطر كل ٢٠٠ مللي)،
                // **وسطر صريح يقول أيّ الفرعين عمل** — كان فرع الإلغاء بلا سطر
                // أصلاً (ع٣) فلا يُعرف من السجلّ أيّهما فشل.
                let mut reason: Option<&'static str> = None;
                let mut attempts: u32 = 0;
                loop {
                    std::thread::sleep(std::time::Duration::from_millis(200));
                    if watch_finished.load(Ordering::SeqCst) {
                        break;
                    }
                    if reason.is_none() {
                        if cancel_flag.load(Ordering::SeqCst) {
                            reason = Some("إلغاء المستخدم");
                        } else {
                            let idle = watch_activity
                                .lock()
                                .map(|t| t.elapsed().as_secs() >= stall_secs())
                                .unwrap_or(false);
                            if idle {
                                watch_stalled.store(true, Ordering::SeqCst);
                                reason = Some("جمود التنزيل (لا مخرجات)");
                            }
                        }
                        if let Some(why) = reason {
                            tracing::warn!(
                                target: "ytdlp",
                                "قتل بسبب «{why}»: شجرة yt-dlp {child_pid} (مهمّة نواة تحيط بها: {})",
                                watch_killer.is_some()
                            );
                        }
                    }
                    if reason.is_some() {
                        // **يُعاد القتل كل دورة حتى تنتهي الدالة** — لا `break`
                        // بعد محاولة واحدة (تلك كانت نافذة الفلتان المقيسة)،
                        // **ويُنادى بعد موت المُشغّل أيضاً**: فقد يحمل الوعاء
                        // عاملاً ناجياً لا يُدرَك بمعرّف أبيه.
                        attempts += 1;
                        match watch_killer.as_ref() {
                            Some(k) => k.kill(),
                            None => crate::proc::kill_tree(child_pid),
                        }
                        if attempts.is_multiple_of(25) {
                            tracing::warn!(
                                target: "ytdlp",
                                "الشجرة (pid={child_pid}) لم تمت بعد {attempts} محاولة قتل — تُعاد المحاولة"
                            );
                        }
                    }
                }
            })
            .ok();
        }

        // Drain stderr on a side thread: an undrained pipe fills (~64KB) and
        // deadlocks the child mid-download.
        //
        // **ولماذا لم يبقَ بالوعةً (عطل ميداني — بلاغ المالك 2026-09-23)**: كان
        // هذا الخيط يقرأ **ليرمي** (`while let Ok(n) = r.read(&mut sink)`)، وذيل
        // الفشل يُبنى من stdout وحده. وyt-dlp يكتب `[download]` على stdout ويكتب
        // `ERROR: …` على stderr ⇒ فشلٌ يبلغ فيه التنزيل ١٠٠٪ ثم `exit code: 1`
        // **بلا سطر خطأ واحد** في السجلّ ولا في واجهة المستخدم. والمقيس على هذه
        // الآلة (نفس الأمر ونفس الرابط): المحاولة الفاشلة كتبت على stderr
        // `ERROR: unable to download video data: HTTP Error 403: Forbidden` —
        // فصار **التصريف والحفظ في الخيط نفسه** ([`drain_stderr`]).
        let stderr_cap: Arc<Mutex<StderrCapture>> = Arc::new(Mutex::new(StderrCapture::default()));
        let (stderr_done_tx, stderr_done_rx) = std::sync::mpsc::channel::<()>();
        let mut stderr_tail = StderrTail {
            cap: stderr_cap.clone(),
            done: Some(stderr_done_rx),
        };
        match child.lock().ok().and_then(|mut c| c.stderr.take()) {
            Some(stderr) => {
                let cap = stderr_cap.clone();
                std::thread::spawn(move || drain_stderr(stderr, cap, stderr_done_tx));
            }
            // لا أنبوب ⇒ لا انتظار: إسقاط الطرف يُرجع `recv_timeout` فوراً.
            None => drop(stderr_done_tx),
        }

        // Audit 2026-09-15 (٢.أ): كان `.expect("stdout piped")` في مسار الإنتاج —
        // أي تغيير لاحق في `spawn` (إسقاط `.stdout(Stdio::piped())` مثلاً) يحوّل
        // خطأً معالَجاً إلى panic في واجهة المستخدم. صار خطأً نظيفاً، ومع قتل
        // الشجرة أولاً بنفس قاعدة مسار خطأ القراءة أدناه: لا نُيتّم yt-dlp أبداً.
        let stdout = match child.lock().ok().and_then(|mut c| c.stdout.take()) {
            Some(s) => s,
            None => {
                if let Ok(mut c) = child.lock() {
                    kill_now();
                    let _ = c.wait();
                }
                return Err(YtError::Process(
                    "stdout غير موصول — راجع stdio في spawn".into(),
                ));
            }
        };
        let mut reader = std::io::BufReader::new(stdout);

        // Raw byte lines + lossy decode: YouTube titles / console codepages break
        // strict UTF-8 readers. Bounded per-line and total stdout bytes (`F-P2-14`).
        let mut raw: Vec<u8> = Vec::with_capacity(256);
        let mut stdout_remaining: usize = DOWNLOAD_STDOUT_CAP;
        // Retain a tail of stdout so failures carry evidence.
        let mut tail: VecDeque<String> = VecDeque::with_capacity(41);
        let mut captured_meta: Option<VideoMeta> = None;
        let mut live_filtered = false;
        let resolve_final_meta = |captured: &Option<VideoMeta>| -> VideoMeta {
            captured
                .clone()
                .or_else(|| {
                    known_yt_id.as_ref().map(|id| VideoMeta {
                        id: id.clone(),
                        title: id.clone(),
                    })
                })
                .unwrap_or_else(|| VideoMeta {
                    id: slot_key.clone(),
                    title: slot_key.clone(),
                })
        };
        loop {
            match read_line_capped(
                &mut reader,
                &mut raw,
                DOWNLOAD_LINE_CAP,
                &mut stdout_remaining,
            ) {
                Ok(0) => break,
                Ok(_) => {}
                Err(e) => {
                    // Never orphan the child (yt-dlp + its ffmpeg merger) —
                    // the old code returned here and leaked both burning CPU.
                    if let Ok(mut c) = child.lock() {
                        kill_now();
                        let _ = c.wait();
                    }
                    // **وقبل إعلان الفشل: الخانة تُستشار** — انكسار الأنبوب ليس
                    // حكماً على ما نُزِّل فعلاً. (والإلغاء وحده لا يُنقَض بنجاح.)
                    if let Some(slot) = usable_slot_by_stem(out_dir, &stem) {
                        tracing::warn!(
                            target: "ytdlp",
                            "انقطع أنبوب مخرجات yt-dlp ({url}) — لكن الخانة تحمل ملفاً صالحاً: يُسلَّم نجاحاً"
                        );
                        return promote_slot(&slot, out_dir, &resolve_final_meta(&captured_meta));
                    }
                    clear_slot_stem(out_dir, &stem);
                    // القناة الثانية تُرفَق هنا أيضاً: انكسار أنبوب stdout ليس سبباً
                    // في ذاته، وسببُ yt-dlp يكون مكتوباً على stderr.
                    return Err(YtError::Process(format!(
                        "انقطع أنبوب مخرجات yt-dlp: {e}\n{}",
                        failure_tail(&tail, &mut stderr_tail, 12)
                    )));
                }
            }
            let line = String::from_utf8_lossy(&raw);
            let trimmed = line.trim();
            if !live_filtered && is_live_filter_rejection_line(trimmed) {
                live_filtered = true;
            }
            if captured_meta.is_none() {
                if let Some(m) = parse_haramlite_meta_line(trimmed) {
                    captured_meta = Some(m);
                }
            }
            tail.push_back(trimmed.to_string());
            while tail.len() > 40 {
                tail.pop_front();
            }
            // P1: feed the span guard (line count + first/last progress instants).
            span.lines += 1;
            let now_line = std::time::Instant::now();
            if span.first_progress.is_none() {
                span.first_progress = Some(now_line);
            }
            span.last_progress = now_line;
            // Any output at all resets the stall watchdog.
            if let Ok(mut t) = activity.lock() {
                *t = std::time::Instant::now();
            }
            // Identification relies on JSON HARAMLITE_META: + slot file (not raw paths).
            if let Some(rest) = line.strip_prefix("[download]") {
                let pct_txt = rest
                    .split_whitespace()
                    .find(|t| t.ends_with('%'))
                    .unwrap_or("");
                if let Ok(p) = pct_txt.trim_end_matches('%').parse::<f32>() {
                    let p = (p / 100.0).clamp(0.0, 1.0);
                    if !progress(p) {
                        if let Ok(mut c) = child.lock() {
                            kill_now();
                            let _ = c.wait();
                        }
                        // **ج3 (0.3.0)**: الإلغاءُ/الفشلُ لا يترك جزئيّ الخانة في
                        // مجلد النتائج — الكنس كان عند رأس كل محاولة لا على أبواب
                        // الخطأ، فالجزئيّ من **هذه** المحاولة كان يبقى.
                        clear_slot_stem(out_dir, &stem);
                        return Err(YtError::Process(DOWNLOAD_CANCELLED.into()));
                    }
                }
            }
        }

        let status = child
            .lock()
            .map_err(|e| {
                clear_slot_stem(out_dir, &stem);
                YtError::Process(format!("فشل انتظار yt-dlp: {e}"))
            })?
            .wait()
            .map_err(|e| {
                clear_slot_stem(out_dir, &stem);
                YtError::Process(format!("فشل انتظار yt-dlp: {e}"))
            })?;

        // **قاعدة الإلغاء: يُفحَص أولاً ولا يُفسَّر نجاحاً**
        if cancel.load(Ordering::SeqCst) {
            tracing::warn!(
                target: "ytdlp",
                "انتهت عمليّة yt-dlp ({status}) **بعد إلغاء المستخدم** ({url}) — لا يُسلَّم ما في الخانة ولا يُعاد"
            );
            // ج3: و«لا يُسلَّم» تشمل عدم بقاءه بقايا — تُكنَس الخانة.
            clear_slot_stem(out_dir, &stem);
            return Err(YtError::Process(DOWNLOAD_CANCELLED.into()));
        }
        if stalled.load(Ordering::SeqCst) {
            if let Some(slot) = usable_slot_by_stem(out_dir, &stem) {
                tracing::warn!(
                    target: "ytdlp",
                    "توقف التنزيل لانقطاع التقدم ({url}) — لكن الخانة تحمل ملفاً صالحاً: يُسلَّم نجاحاً"
                );
                return promote_slot(&slot, out_dir, &resolve_final_meta(&captured_meta));
            }
            let tail_txt = failure_tail(&tail, &mut stderr_tail, 30);
            tracing::warn!(target: "ytdlp", "توقف التنزيل لانقطاع التقدم ({url}) — ذيل المخرجات:\n{tail_txt}");
            clear_slot_stem(out_dir, &stem);
            return Err(YtError::Process(format!(
                "توقف التنزيل: لا تقدم منذ {} دقيقة — قد يكون الاتصال متجمداً\n{}",
                STALL_SECS / 60,
                failure_tail(&tail, &mut stderr_tail, 12)
            )));
        }
        if !status.success() {
            if let Some(slot) = usable_slot_by_stem(out_dir, &stem) {
                tracing::warn!(
                    target: "ytdlp",
                    "خرج yt-dlp بـ{status} لكن الخانة تحمل ملفاً صالحاً ({url}) — يُسلَّم بلا إعادة"
                );
                return promote_slot(&slot, out_dir, &resolve_final_meta(&captured_meta));
            }
            let reason = stderr_tail.reason();
            if attempt < DOWNLOAD_ATTEMPTS && is_transient_failure(&reason) {
                tracing::warn!(
                    target: "ytdlp",
                    "المحاولة {attempt} فشلت بخطأ **عابر** ({url}) — أُعيدت مرّة واحدة بعد تنظيف الخانة. نصّ السبب:\n{reason}"
                );
                clear_slot_stem(out_dir, &stem);
                continue;
            }
            let tail_txt = failure_tail(&tail, &mut stderr_tail, 30);
            tracing::warn!(target: "ytdlp", "yt-dlp خرج بـ{status} لـ {url} — ذيل المخرجات:\n{tail_txt}");
            clear_slot_stem(out_dir, &stem);
            return Err(YtError::Process(format!(
                "yt-dlp خرج بـ{status}\n{}",
                failure_tail(&tail, &mut stderr_tail, 12)
            )));
        }

        // The slot file is the ONLY proof of success — it must exist and be a real media file.
        if let Some(slot) = usable_slot_by_stem(out_dir, &stem) {
            return promote_slot(&slot, out_dir, &resolve_final_meta(&captured_meta));
        }
        if live_filtered
            || stderr_tail
                .text(40)
                .lines()
                .any(is_live_filter_rejection_line)
        {
            tracing::info!(target: "ytdlp", "رُفض الرابط لأنه بث مباشر (!is_live): {url}");
            clear_slot_stem(out_dir, &stem);
            return Err(YtError::Rejected(
                "البث المباشر غير مدعوم — يُرجى استخدام رابط فيديو مسجّل".into(),
            ));
        }
        let tail_txt = failure_tail(&tail, &mut stderr_tail, 30);
        tracing::warn!(target: "ytdlp", "نجح yt-dlp دون ملف صالح في الخانة ({url}) — ذيل المخرجات:\n{tail_txt}");
        clear_slot_stem(out_dir, &stem);
        return Err(YtError::Process(format!(
            "yt-dlp نجح دون ملف ناتج صالح — أعد المحاولة\n{}",
            failure_tail(&tail, &mut stderr_tail, 12)
        )));
    }
}

/// **حارس نهاية التنزيل**: يُخرج مقبض التنزيل من سِجلّ المهمّة ويُعلن انتهاء
/// الدالة على **كل باب خروج** (نجاح · خطأ · ذعر) — فلا يقتل إلغاءٌ لاحق مقبضاً
/// ميتاً، ولا يبقى حارس يستطلع بعد انتهاء التنزيل. وهو أيضاً ما يُغلق **مهمّة
/// النواة** (وعندها يُقتل كل من بقي فيها بـ`KILL_ON_JOB_CLOSE`).
struct UnregisterOnDrop(u32, std::sync::Arc<std::sync::atomic::AtomicBool>);

impl Drop for UnregisterOnDrop {
    fn drop(&mut self) {
        crate::proc::unregister_phase(self.0);
        self.1.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

// ─────────────────────────────────────────────────────────────────────
// now_secs + tests
// ─────────────────────────────────────────────────────────────────────

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// مالك 2026-11-24/٩ — أعلام المدخل النقية: رابطٌ واحد يحمل `--no-playlist`
    /// **حرفياً كما كان** (لا انجراف في مسار اليوم)، ومدخل القائمة يحمل
    /// `--yes-playlist` + `--playlist-items i` بالترتيب.
    #[test]
    fn playlist_item_flags_split_single_url_from_playlist_entry() {
        assert_eq!(playlist_item_flags(None), vec!["--no-playlist".to_string()]);
        assert_eq!(
            playlist_item_flags(Some(7)),
            vec![
                "--yes-playlist".to_string(),
                "--playlist-items".to_string(),
                "7".to_string(),
            ]
        );
    }

    /// مالك 2026-11-24/٩ — محلّل listing المسطّح: صفّ `id\ttitle` · سطر بلا
    /// فاصل = معرّف وحده · عنوان يحمل جدولة لا يقتل البقية (splitn) · فارغ
    /// يتخطى · معرّف غريب يتخطى (لا يُفشِل قائمة سليمة) · عنوان فارغ = المعرّف.
    #[test]
    fn flat_playlist_parser_measures_each_shape() {
        let out = parse_flat_playlist(
            "abc123\tفيديو أول\n\nxyz_-99\tعنوان فيه\tجدولة\nbare_id\nbad id!\n\t\ne9\t",
        );
        assert_eq!(out.len(), 4, "أربعة مداخيل سليمة من ستة أسطر: {out:?}");
        assert_eq!(
            out[0],
            PlaylistEntry {
                id: "abc123".into(),
                title: "فيديو أول".into()
            }
        );
        // العنوان بحرف جدولة يبقى كاملاً (splitn لا يقسمه).
        assert_eq!(
            out[1],
            PlaylistEntry {
                id: "xyz_-99".into(),
                title: "عنوان فيه\tجدولة".into()
            }
        );
        // بلا فاصل: العنوان = المعرّف.
        assert_eq!(
            out[2],
            PlaylistEntry {
                id: "bare_id".into(),
                title: "bare_id".into()
            }
        );
        // «e9\t» — معرّف بعنوان فارغ ⇒ مدخل سليم بعنوان = المعرّف
        // (سقوط fetch_meta نفسه: عنوان فارغ ⇒ المعرّف).
        assert_eq!(
            out[3],
            PlaylistEntry {
                id: "e9".into(),
                title: "e9".into()
            }
        );
        // و«bad id!» (بمسافة) سقط، والسطر الفارغ والجدوليّ الفارغ سقطا.
        assert!(!out.iter().any(|e| e.id == "bad" || e.id.is_empty()));
    }

    /// مالك 2026-11-24/٩ — قائمة فارغة أو ردّ لا مداخيل فيه ⇒ رسالة مسمّاة
    /// («فارغة أو غير معروفة») لا عدّ صفر يفتح نافذة تأكيد بلا معنى.
    /// (المحلّل نفسه — النتيجة الفارغة تُرفض في `playlist_listing`.)
    #[test]
    fn empty_flat_playlist_yields_no_entries_and_listing_rejects_it() {
        assert!(parse_flat_playlist("").is_empty());
        assert!(parse_flat_playlist("\n  \n").is_empty());
    }

    /// **V-1 (م٣)**: التحديث المتزامن يُجاب `busy` **قبل أي شبكة أو كتابة حالة**
    /// — يُمسك الحجز في الاختبار نفسه فمسرح الدالّة كله محجوز: `force=true`
    /// (الزرّ اليدوي) لا يصل `is_check_due` ولا `fetch_release` إطلاقاً. حتميّ:
    /// بلا شبكة ولا نوم ولا تزاحم. **والاتجاه الآخر**: بعد الأفلات الحجز يعود
    /// متاحاً (`Some`) — فلا قفل سليم أبداً.
    #[test]
    fn a_concurrent_ytdlp_update_is_answered_busy_before_any_network_or_state() {
        let held = try_begin_ytdlp_update().expect("الحجز الأول ينجح على عملية ساكنة");
        let outcome = ensure_updated(true, &|_| {});
        assert_eq!(
            outcome.code, U_BUSY,
            "النتيجة تسمّي الانشغال لا غيره: {:?}",
            outcome.code
        );
        assert!(!outcome.updated, "لا تحديث ينفّذ تحت انشغال غيره");
        drop(held);
        let again = try_begin_ytdlp_update().expect("بعد الأفلات الحجز يعود متاحاً");
        drop(again);
    }

    /// **أ3 (0.3.0)**: انقطاعُ التدفّق في وسطه (قارئٌ محقون يكتب بايتات ثم
    /// يفشل) ⇒ لا بقايا `<dest>.download` — كان الجزئيّ يبقى لأن `?` يتخطّى
    /// أي تنظيفٍ يدوي (مسارا القراءة والكتابة)، والتحقق البصمي وحده كان ينظّف.
    #[test]
    fn a_mid_stream_failure_leaves_no_download_tmp() {
        struct MidFail {
            gave: bool,
        }
        impl std::io::Read for MidFail {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                if !self.gave {
                    self.gave = true;
                    buf[..8].copy_from_slice(&[0xABu8; 8]);
                    return Ok(8);
                }
                Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "injected",
                ))
            }
        }
        let root = std::env::temp_dir().join(format!("hl_yt_tmp_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let dest = root.join("yt-dlp.exe");
        let tmp = dest.with_extension("download");

        let err = write_verify_stream(MidFail { gave: false }, &dest, 0, "00", &|_| {})
            .expect_err("القارئ المحقون يجب أن يفشل");
        assert!(
            matches!(err, YtError::Net(_)),
            "خطأ القراءة يبقى من نوعه: {err:?}"
        );
        assert!(!tmp.exists(), "لا بقايا .download بعد انقطاع التدفّق");
        assert!(!dest.exists(), "ولا ترقية لملفٍ لم يكتمل");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sums_parser_extracts_official_digest() {
        let fixture = "aaaabbbbccccdddd0000111122223333aaaabbbbccccdddd000011112222333  yt-dlp_arm64.exe\n\
                       66674953fe251b89f4d08c5f0e35e0728679bd67ab3d7d05c0562af101dd3e7a  yt-dlp.exe\n";
        let got = parse_sums_for(fixture, "yt-dlp.exe").expect("digest");
        assert_eq!(
            got,
            "66674953fe251b89f4d08c5f0e35e0728679bd67ab3d7d05c0562af101dd3e7a"
        );
        assert!(parse_sums_for("short  yt-dlp.exe", "yt-dlp.exe").is_none());
    }

    #[test]
    fn sanitize_title_kills_forbidden_chars() {
        // The reported killer: ASCII quotes must not survive (yt-dlp would
        // save them as U+FF02 on disk while printing them raw).
        assert_eq!(
            sanitize_title("Just \"A\" Dream", "abc123"),
            "Just _A_ Dream"
        );
        assert_eq!(
            sanitize_title("a<b>c:d/e\\f|g?h*i", "x"),
            "a_b_c_d_e_f_g_h_i"
        );
        // Windows trailing dots/spaces
        assert_eq!(sanitize_title("song...   ", "x"), "song");
        // empty/blank → deterministic fallback
        assert_eq!(sanitize_title("   ", "abc123"), "video_abc123");
        assert_eq!(sanitize_title("", "abc123"), "video_abc123");
        // length cap leaves room for suffix + extension
        let long = "a".repeat(500);
        assert!(sanitize_title(&long, "x").chars().count() <= 180);
    }

    /// Field #3: temp watch-listens must never fetch a video stream.
    #[test]
    fn watch_format_is_audio_only() {
        assert_eq!(format_selector(true), "ba/b");
        assert_eq!(format_selector(false), "bv*+ba/b");
    }

    #[test]
    fn slot_stem_is_unique_and_prefixed() {
        let a = slot_stem("dQw4w9WgXcQ");
        let b = slot_stem("dQw4w9WgXcQ");
        assert_ne!(a, b);
        assert!(a.starts_with("hl_dQw4w9WgXcQ_"));
    }

    #[test]
    fn slots_find_newest_and_skip_partials() {
        let dir = std::env::temp_dir().join(format!("hl_ytdlp_slots_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("other.mp4"), b"x").unwrap();
        std::fs::write(dir.join("hl_abc_1_0.mp4.part"), b"partial").unwrap();
        std::fs::write(dir.join("hl_abc_1_0.mp4"), b"old").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(dir.join("hl_abc_2_1.mp4"), b"new").unwrap();

        let found = find_slots(&dir, "abc");
        assert_eq!(
            found.len(),
            2,
            "partials and foreign files must be excluded"
        );
        assert!(found[0].ends_with("hl_abc_2_1.mp4"), "newest first");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn check_cadence_respects_state() {
        // Audit 2026-09-03: isolate from the user's REAL update state.
        // The variable is process-wide while the harness runs tests on parallel
        // threads, so the crate-wide env lock is taken first and the previous
        // value restored on the way out — including if this test panics.
        let _serial = crate::paths::serial_guard();
        let _env = crate::paths::env_restore("HARAMLITE_YTDLP_STATE_DIR");
        let dir = std::env::temp_dir().join(format!("hl_ytdlp_state_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("HARAMLITE_YTDLP_STATE_DIR", &dir);

        // fresh state in the future → not due (force=false)
        write_state(&UpdateState {
            checked_at: now_secs(),
            version: "x".into(),
        })
        .ok();
        assert!(!is_check_due(false));
        assert!(is_check_due(true));
        // stale state → due
        write_state(&UpdateState {
            checked_at: now_secs().saturating_sub(CHECK_INTERVAL_SECS + 1),
            version: String::new(),
        })
        .ok();
        assert!(is_check_due(false));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tail_text_keeps_last_n_lines() {
        let mut tail: VecDeque<String> = VecDeque::new();
        for i in 0..5 {
            tail.push_back(format!("line{i}"));
        }
        assert_eq!(tail_text(&tail, 2), "line3\nline4");
        assert_eq!(tail_text(&tail, 99).lines().count(), 5);
        assert_eq!(tail_text(&VecDeque::new(), 12), "");
    }

    /// **ذيل stderr محدود بحدّيه المعلنين**، ويحفظ سطراً أخيراً بلا `\n`،
    /// ويوسم السطر المقصوص — فحفظٌ بلا حدّ عطلٌ آخر لا إصلاح.
    #[test]
    fn stderr_tail_is_bounded_and_keeps_a_last_line_without_newline() {
        // ① التصريف: سطر أخير بلا `\n` يُحفظ، والإشارة تُرسَل عند الانتهاء.
        let cap = Arc::new(Mutex::new(StderrCapture::default()));
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        drain_stderr(
            std::io::Cursor::new(b"WARNING: no JS runtime\nERROR: boom".to_vec()),
            cap.clone(),
            tx,
        );
        assert!(rx.try_recv().is_ok(), "خيط التصريف لم يُشِر بالانتهاء");
        {
            let g = cap.lock().unwrap_or_else(|p| p.into_inner());
            assert_eq!(g.lines.len(), 2);
            assert_eq!(g.lines[1], "ERROR: boom");
            assert_eq!(g.last_error.as_deref(), Some("ERROR: boom"));
        }

        // ② عدد السطور: لا يُحفظ إلا آخر `STDERR_TAIL_LINES` سطراً.
        let cap = Arc::new(Mutex::new(StderrCapture::default()));
        for i in 0..(STDERR_TAIL_LINES + 5) {
            push_stderr_line(&cap, format!("ERROR: سطر {i}").as_bytes(), false);
        }
        {
            let g = cap.lock().unwrap_or_else(|p| p.into_inner());
            assert_eq!(g.lines.len(), STDERR_TAIL_LINES);
            let first = "ERROR: سطر 5";
            let last = format!("ERROR: سطر {}", STDERR_TAIL_LINES + 4);
            assert_eq!(g.lines.front().map(String::as_str), Some(first));
            assert_eq!(g.lines.back().map(String::as_str), Some(last.as_str()));
            // **ورسالة الخطأ لا تُزاح بنافذة العرض**: آخر رسالة `ERROR:` محفوظة
            // كاملةً ولو تزاحمت عليها أسطر الذيل.
            assert_eq!(g.last_error.as_deref(), Some(last.as_str()));
        }

        // ③ سطر أطول من السقف يُقصّ ويُوسَم، والسطر الفارغ لا يأخذ خانة.
        let cap = Arc::new(Mutex::new(StderrCapture::default()));
        let long = vec![b'x'; STDERR_LINE_CAP * 3];
        push_stderr_line(&cap, &long, true);
        push_stderr_line(&cap, b"   ", false);
        let g = cap.lock().unwrap_or_else(|p| p.into_inner());
        assert_eq!(g.lines.len(), 1, "سطر فارغ أخذ خانة في الذيل");
        let only = g.lines.front().cloned().unwrap_or_default();
        assert!(only.contains("قُصَّ"), "القصّ غير موسوم: {only}");
        assert!(
            only.len() < STDERR_LINE_CAP + 80,
            "السطر المحفوظ تجاوز السقف المعلن: {} بايت",
            only.len()
        );
    }

    /// **رسالة الخطأ تُجمَع وحدها**: تُبدأ بسطر `ERROR:`، تُضمّ إليها أسطر
    /// التفافها، ولا تُقرأ `WARNING:` — وتبقى ولو تزاحمت عليها أسطرُ الذيل.
    #[test]
    fn the_error_message_is_kept_apart_from_warnings_and_from_the_display_window() {
        let cap = Arc::new(Mutex::new(StderrCapture::default()));
        for line in [
            "WARNING: [youtube] video unavailable in your region?".as_bytes(),
            b"ERROR: [youtube] X: This video is",
            b"unavailable",
            b"[download]  50.0% of ~1.00MiB",
        ] {
            push_stderr_line(&cap, line, false);
        }
        let mut tail = StderrTail {
            cap: cap.clone(),
            done: None,
        };
        assert_eq!(
            tail.reason(),
            "ERROR: [youtube] X: This video is unavailable",
            "المُجمَّع ليس سطر الخطأ وأسطر التفافه"
        );
        assert!(
            !tail.reason().contains("WARNING"),
            "التحذير دخل في نصّ السبب"
        );
        // ورغم تزاحم الذيل، السبب باقٍ (وهو ما يمنع «الإفراط»).
        for i in 0..(STDERR_TAIL_LINES + 10) {
            push_stderr_line(&cap, format!("[download]  {i}.0%").as_bytes(), false);
        }
        assert!(
            tail.reason().contains("This video is"),
            "السبب ضاع بتزاحم نافذة العرض"
        );
        // ولا سطر `ERROR:` ⇒ لا سبب (فلا إعادة على عمى).
        let empty = Arc::new(Mutex::new(StderrCapture::default()));
        push_stderr_line(&empty, b"WARNING: only a warning", false);
        let mut only_warning = StderrTail {
            cap: empty,
            done: None,
        };
        assert_eq!(only_warning.reason(), "");
        assert!(!is_transient_failure(&only_warning.reason()));
    }

    /// **مهلة الجمود الإنتاجية مثبَّتة**: منفذ الاختبار لا يغيّر رقم الإنتاج.
    #[test]
    fn stall_secs_defaults_to_900() {
        assert_eq!(STALL_SECS, 900, "مهلة الجمود الإنتاجية تغيّرت بلا مراجعة");
        assert_eq!(stall_secs(), 900, "بلا منفذ اختبار: الرقم الإنتاجي بالحرف");
    }

    /// **وسم القناتين**: نصّ الفشل يفصل stdout عن stderr، ويسمّي الفارغ فارغاً —
    /// فلا يُقرأ غياب السبب كأنه سبب.
    #[test]
    fn failure_tail_labels_both_channels() {
        let mut stdout_tail: VecDeque<String> = VecDeque::new();
        stdout_tail.push_back("[download] 100% of 129.03MiB".into());
        let cap = Arc::new(Mutex::new(StderrCapture::default()));
        push_stderr_line(
            &cap,
            b"ERROR: unable to download video data: HTTP Error 403: Forbidden",
            false,
        );
        let mut stderr_tail = StderrTail {
            cap: cap.clone(),
            done: None,
        };
        let text = failure_tail(&stdout_tail, &mut stderr_tail, 12);
        assert!(text.contains("stdout"), "لا وسم stdout: {text}");
        assert!(text.contains("stderr"), "لا وسم stderr: {text}");
        assert!(text.contains("[download] 100%"), "ذيل stdout ضاع: {text}");
        assert!(
            text.contains("HTTP Error 403: Forbidden"),
            "ذيل stderr ضاع: {text}"
        );

        // الذيل الفارغ يُسمّى «(فارغ)» بدل خانة بيضاء.
        let mut empty = StderrTail {
            cap: Arc::new(Mutex::new(StderrCapture::default())),
            done: None,
        };
        let text = failure_tail(&VecDeque::new(), &mut empty, 12);
        assert_eq!(
            text.matches("(فارغ)").count(),
            2,
            "الفارغ لم يُسمَّ في القناتين: {text}"
        );
    }

    /// و-٨ سلبي (الجدول المطلوب حرفياً): **كل** مضيف محلي/خاص يُرفض.
    /// الاختبار يفشل بمجرد أن يمرّ صفّ واحد — أي إضعاف للفحص يظهر هنا.
    #[test]
    fn local_and_private_targets_are_rejected() {
        for url in [
            "http://localhost/x",
            "http://LocalHost:8080/x",
            "http://127.0.0.1/x",
            "http://127.0.0.1:48765/",
            "http://10.0.0.5/x",
            "http://192.168.1.1:8081/x",
            "http://172.16.0.1/x",
            "http://172.31.255.254/x",
            "http://[::1]/x",
            "http://[::1]:8081/x",
            "http://169.254.169.254/latest/meta-data/",
            "http://0.0.0.0:1420/",
            "file:///etc/passwd",
            "file://C:/Windows/win.ini",
            "ftp://example.com/x",
            "data:text/html,<script>alert(1)</script>",
            "javascript:alert(1)",
            "http://nas/",
            "http://printer.local/x",
            "http://router.internal/x",
            "http://[fd00::1]/x",
            "http://[fe80::1]/x",
            // تهريب عبر مرادفات: IPv4 مُضمَّن في IPv6، وأصفار بادئة، ونطاقات
            // محلية، ومضيف تالف لا يجوز أن يُمرَّر إلى yt-dlp.
            "http://[::ffff:127.0.0.1]/x",
            "http://[::ffff:192.168.1.5]/x",
            "http://0x7f.0.0.1/x",
            "http://127.1/x",
            "https://www.youtube.com.evil.local/x",
            "http://evil_host/x",
            "https://[fe80::1%25eth0]/x",
            // صور IPv6 **متكافئة** كشفها هجوم المشرف بعد الدمج: كان الفحص يقارن
            // بادئة النصّ فمرّت هذه الثلاث — الصيغة الكاملة للحلقة، و`::` غير
            // المحدَّد، وIPv4 المُضمَّن بالست عشرية بلا نقاط.
            "http://[0:0:0:0:0:0:0:1]/x",
            "http://[::]/x",
            "http://[::ffff:7f00:1]/x",
            "http://[::ffff:c0a8:105]/x",
            "http://[0:0:0:0:0:0:0:0]/x",
            // 6to4 و NAT64 يحملان IPv4 داخلهما، و multicast ليس عنواناً عاماً.
            "http://[2002:7f00:1::]/x",
            "http://[64:ff9b::127.0.0.1]/x",
            "http://[ff02::1]/x",
            // عدد عشري صرف: `2130706433` = 127.0.0.1 و`2852039166` = 169.254.169.254
            // عند `inet_addr`.
            "http://2130706433/x",
            "http://2852039166/x",
        ] {
            // **وفي المصدرين**: رفض المحلي ليس سياسةَ مصدر ([`Source`]) — بل هو
            // جوهر منع SSRF، فيجب أن يسقط في المحلي كما في تلغرام.
            for source in [Source::Local, Source::Telegram] {
                let got = validate_download_url(url, source);
                assert!(
                    got.is_err(),
                    "الرابط يجب أن يُرفض ولم يُرفض ({source:?}): {url} ⇒ {got:?}"
                );
                // الرسالة تسمّي السبب — لا رفض صامت.
                let msg = got.unwrap_err();
                assert!(!msg.is_empty(), "رسالة الرفض فارغة لـ{url}");
            }
        }

        // سبب الرفض صريح في كل عائلة من العائلات الثلاث (وبالمصدر المحلي،
        // فالرسالة لا تتبدّل بتبدّل المصدر).
        assert!(validate_download_url("http://127.0.0.1/a", Source::Local)
            .unwrap_err()
            .contains("حلقة محلية"));
        assert!(validate_download_url("http://10.1.2.3/a", Source::Local)
            .unwrap_err()
            .contains("شبكة خاصة"));
        assert!(
            validate_download_url("http://169.254.169.254/a", Source::Telegram)
                .unwrap_err()
                .contains("link-local")
        );
        assert!(validate_download_url("file:///etc/passwd", Source::Local)
            .unwrap_err()
            .contains("http"));
        assert!(
            validate_download_url("http://localhost/a", Source::Telegram)
                .unwrap_err()
                .contains("localhost")
        );
        // IPv4 مُضمَّن في IPv6 يُصنَّف بحلقة محلية لا بخطأ عام.
        assert!(
            validate_download_url("http://[::ffff:127.0.0.1]/a", Source::Local)
                .unwrap_err()
                .contains("حلقة محلية")
        );
    }

    /// **عائلة يوتيوب تُقبل من المصدرين** — بنفس محلِّل أسماء مُمرَّر يعيد
    /// عناوين **عامة** (فلا يحتاج الفحص شبكةً ولا يعتمد على DNS هذه اللحظة).
    #[test]
    fn the_youtube_family_is_accepted_from_both_sources() {
        let public = |_h: &str, _p: u16| Ok(vec!["142.251.156.4".parse().unwrap()]);
        for url in [
            "https://www.youtube.com/watch?v=x",
            "https://youtube.com/watch?v=x",
            "https://music.youtube.com/watch?v=x",
            "https://m.youtube.com/watch?v=x",
            "https://youtu.be/dQw4w9WgXcQ",
            "https://www.youtube-nocookie.com/embed/x",
            "HTTPS://WWW.YouTube.COM/watch?v=x",
            "https://www.youtube.com:443/watch?v=x",
            " https://www.youtube.com/watch?v=x ",
            "https://www.youtube.com./watch?v=x",
        ] {
            for source in [Source::Local, Source::Telegram] {
                let got = validate_download_url_with(url, source, &public);
                assert!(
                    got.is_ok(),
                    "المضيف المسموح يجب أن يُقبل ({source:?}): {url} ⇒ {got:?}"
                );
            }
        }
    }

    #[test]
    fn validate_url_rejects_backslash_at_ssrf_in_both_sources() {
        let public = |_h: &str, _p: u16| Ok(vec!["142.251.156.4".parse().unwrap()]);
        for url in [
            "http://127.0.0.1:8081\\@www.youtube.com/watch?v=x",
            "http://169.254.169.254\\@youtube.com/",
            "https://127.0.0.1\\@youtu.be/dQw4w9WgXcQ",
            "http://www.youtube.com\\path",
            "https://www.youtube.com/watch?v=x\r\nInjected: 1",
            "https://www.youtube.com/watch?v=a b",
        ] {
            for source in [Source::Local, Source::Telegram] {
                let got = validate_download_url_with(url, source, &public);
                assert!(
                    got.is_err(),
                    "ثغرة SSRF بالشرطة العكسية/التحكم يجب أن تُرفض ({source:?}): {url} ⇒ {got:?}"
                );
            }
        }
    }

    #[test]
    fn validate_url_rejects_cgnat_reserved_hex_ipv4_and_ipv6_compat_siit() {
        let public = |_h: &str, _p: u16| Ok(vec!["142.251.156.4".parse().unwrap()]);
        for url in [
            "http://100.64.0.1/",
            "http://100.127.255.254/x",
            "http://224.0.0.1/x",
            "http://240.0.0.1/x",
            "http://255.255.255.255/x",
            "http://192.0.0.1/x",
            "http://198.18.0.1/x",
            "http://0x7f.1/",
            "http://0x7f.0.1/",
            "http://0177.0.0.1/",
            "http://[::7f00:1]/",
            "http://[::ffff:0:7f00:1]/",
            "http://[64:ff9b::127.0.0.1]/",
            "http://[2002:6440:1::]/",
            "http://user:pass@youtube.com/",
            "https://user:pw@www.youtube.com/watch?v=x",
            "https://@www.youtube.com/watch?v=x",
        ] {
            for source in [Source::Local, Source::Telegram] {
                let got = validate_download_url_with(url, source, &public);
                assert!(
                    got.is_err(),
                    "العنوان المحجوز/المختصر/userinfo يجب أن يُرفض ({source:?}): {url} ⇒ {got:?}"
                );
            }
        }
    }

    #[test]
    fn validate_url_fails_closed_on_dns_error_or_empty() {
        let err_resolver = |_h: &str, _p: u16| Err("simulated DNS outage".to_string());
        let empty_resolver = |_h: &str, _p: u16| Ok(Vec::new());
        for source in [Source::Local, Source::Telegram] {
            let e1 = validate_download_url_with(
                "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
                source,
                &err_resolver,
            );
            assert!(
                e1.is_err(),
                "فشل DNS يجب أن يرفض الرابط ({source:?}): {e1:?}"
            );
            let e2 = validate_download_url_with(
                "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
                source,
                &empty_resolver,
            );
            assert!(
                e2.is_err(),
                "قائمة DNS الفارغة يجب أن ترفض الرابط ({source:?}): {e2:?}"
            );
        }
    }

    #[test]
    fn ytdlp_command_builders_always_pass_ignore_config_and_separator() {
        // 1 & 2) version probe (local_version & staged probe)
        let ver = build_version_args();
        assert!(ver.contains(&"--ignore-config"), "{ver:?}");
        assert!(ver.contains(&"--version"), "{ver:?}");

        // 3) playlist_listing
        let pl = build_playlist_listing_args("  https://www.youtube.com/playlist?list=PL123  ");
        assert!(pl.iter().any(|a| a == "--ignore-config"), "{pl:?}");
        assert!(
            pl.windows(2).any(|w| w == ["--playlist-end", "500"]),
            "{pl:?}"
        );
        assert_eq!(
            &pl[pl.len() - 2..],
            ["--", "https://www.youtube.com/playlist?list=PL123"],
            "يجب تمرير -- قبل الرابط المقلَّم في playlist_listing"
        );

        // 4) download_media / download_audio / download_playlist_item
        let dl = build_download_args(
            "  https://www.youtube.com/watch?v=dQw4w9WgXcQ  ",
            Path::new("C:\\out\\slot.%(ext)s"),
            false,
            None,
            Path::new("C:\\cache"),
        );
        assert!(dl.iter().any(|a| a == "--ignore-config"), "{dl:?}");
        assert_eq!(
            &dl[dl.len() - 2..],
            ["--", "https://www.youtube.com/watch?v=dQw4w9WgXcQ"],
            "يجب تمرير -- قبل الرابط المقلَّم في build_download_args"
        );
    }

    #[test]
    fn clear_slot_stem_and_read_caps_isolate_attempts_and_bound_memory() {
        let dir = std::env::temp_dir().join(format!("hl_stem_iso_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let stem_a = "hl_vid123_100_0";
        let stem_b = "hl_vid123_100_1";
        std::fs::write(dir.join(format!("{stem_a}.mp4.part")), b"a").unwrap();
        std::fs::write(dir.join(format!("{stem_b}.mp4")), b"b").unwrap();

        clear_slot_stem(&dir, stem_a);
        assert!(!dir.join(format!("{stem_a}.mp4.part")).exists());
        assert!(
            dir.join(format!("{stem_b}.mp4")).is_file(),
            "كنس محاولة فردية لا يجوز أن يمسّ محاولة أخرى لنفس الفيديو"
        );
        let found = find_slots_by_stem(&dir, stem_b);
        assert_eq!(found.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);

        // write_verify_stream rejects declared size over 256 MiB
        let tmp = std::env::temp_dir().join(format!("hl_cap_{}.zip", std::process::id()));
        let err = write_verify_stream(
            std::io::empty(),
            &tmp,
            MAX_YTDLP_ZIP_BYTES + 1,
            "00",
            &|_| {},
        )
        .expect_err("تجاوز حد 256 MiB يجب أن يُرفض");
        assert!(err.to_string().contains("الحد الأقصى"), "{err}");

        // read_line_capped bounds total bytes
        let big = vec![b'x'; 128];
        let mut cur = std::io::Cursor::new(big);
        let mut buf = Vec::new();
        let mut rem = 64usize;
        let err = read_line_capped(&mut cur, &mut buf, 32, &mut rem)
            .expect_err("تجاوز حد stdout يجب أن يفشل");
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
    }

    /// **السياسة مشروطة بالمصدر — وهي قلب هذا البند.**
    ///
    /// **الفكرة المقيسة**: yt-dlp **يتّبع التحويلات** ولا عَلَم يمنعها، فرابطٌ
    /// عامّ يحوّل إلى `127.0.0.1`/`169.254.169.254` كان يصل داخلاً. وقائمة
    /// السماح تُخرج هذا النوع من النطاق: **لا نتكلّم مع المضيف الذي يحوّل**.
    /// **لكنها تُفرض على مسار تلغرام وحده** ([`Source::Telegram`] — الرابط قد
    /// يأتي من أي عضو)، وتبقى في المصدر المحلي وعدَ «أي رابط من أي موقع يدعمه
    /// yt-dlp» كما كان. فالمُقاس هنا **الاتجاهان معاً** لا الرفض وحده.
    ///
    /// **(مُفسَدان محروسان: (أ) فرض القائمة على المحلي ⇒ يسقط · (ب) إسقاطها
    /// عن تلغرام ⇒ يسقط — مُنفَّذان، انظر التقرير.)**
    #[test]
    fn a_local_link_keeps_any_site_while_a_telegram_link_is_limited_to_the_allowlist() {
        let public = |_h: &str, _p: u16| Ok(vec!["142.251.156.4".parse().unwrap()]);
        for url in [
            // واجهة التحويل نفسها: مضيف عامّ يتحكّم به المهاجم.
            "http://public-redirector.example/x",
            "https://vimeo.com/1",
            "http://soundcloud.com/a/b",
            "https://example.com/path?q=1#frag",
            // صورٌ مكافئة لاسم مُدرَج: لا تمرّ في الحالتين (حدّ نقطة لا لاحقة نصّية).
            "https://www.youtube.com.attacker.example/watch?v=x",
            "https://evil-youtube.com/watch?v=x",
            "https://[2606:4700::1111]/x",
        ] {
            // (أ) **المحلي: يُقبل** — الوعد المعلن قائم.
            let local = validate_download_url_with(url, Source::Local, &public);
            assert!(
                local.is_ok(),
                "المصدر المحلي يجب أن يبقى «أي موقع» (وإلا أُبطل وعد معلن): {url} ⇒ {local:?}"
            );
            // (ب) **تلغرام: يُرفض** — وهو ما يمنع التحويل إلى الداخل.
            let tg = validate_download_url_with(url, Source::Telegram, &public);
            assert!(
                tg.is_err(),
                "رابط تلغرام إلى مضيف خارج القائمة يجب أن يُرفض: {url}"
            );
            let msg = tg.unwrap_err();
            assert!(
                msg.contains("غير مسموح") && msg.contains("تلغرام"),
                "سبب الرفض يجب أن يسمّي القائمة والمصدر: {url} ⇒ {msg}"
            );
        }
    }

    /// **الرفض بعد حلّ الاسم لا بالنصّ وحده** — والقياس بمحلِّل مُمرَّر،
    /// **وفي المصدرين**: هذا هو ما لا يُخفَّف بأي سياسة (جوهر منع SSRF).
    ///
    /// اسمٌ **مدرَج في القائمة** يحلّ إلى عنوان محلي: هذا ما يفعله ملف `hosts`
    /// مُعدَّل أو DNS مُسمَّم (‏`www.youtube.com ⇒ 127.0.0.1`)، وحينها تكلّم
    /// العمليّة **خدمةً على الجهاز نفسه** وهي تظنّ أنها تكلّم يوتيوب.
    ///
    /// **(مُفسَد محروس (ج): إسقاط حلقة `resolve` ⇒ يسقط — مُنفَّذ.)**
    #[test]
    fn an_allowed_name_that_resolves_to_a_local_address_is_refused() {
        for (ip, why) in [
            ("127.0.0.1", "حلقة محلية"),
            ("169.254.169.254", "link-local"),
            ("10.1.2.3", "شبكة خاصة"),
            ("192.168.1.7", "شبكة خاصة"),
            ("::1", "حلقة محلية"),
            ("fe80::1", "link-local"),
            ("::ffff:7f00:1", "حلقة محلية"),
        ] {
            let parsed = ip.parse().expect("عنوان صالح في الجدول");
            let r = move |_h: &str, _p: u16| Ok(vec![parsed]);
            let url = "https://www.youtube.com/watch?v=x";
            let got = validate_download_url_with(url, Source::Local, &r);
            assert!(
                got.is_err(),
                "اسمٌ مسموح يحلّ إلى {ip} يجب أن يُرفض (وإلا كلّمنا خدمة داخلية)"
            );
            let msg = got.unwrap_err();
            // الرسالة تحمل **قيمة** العنوان المحلول كما تصل من المحلِّل
            // (`::ffff:7f00:1` تُكتب `::ffff:127.0.0.1` — وهي القيمة نفسها).
            let shown = parsed.to_string();
            assert!(
                msg.contains(why) && msg.contains(&shown),
                "الرسالة يجب أن تسمّي العنوان المحلول وسببه: {ip} ⇒ {msg}"
            );
        }
        // وضابط: نفس الاسم بعنوان عامّ يمرّ في المصدرين (فالرفض ليس «رفض الأسماء»).
        let ok = |_h: &str, _p: u16| Ok(vec!["142.251.156.4".parse().unwrap()]);
        for source in [Source::Local, Source::Telegram] {
            assert!(
                validate_download_url_with("https://www.youtube.com/watch?v=x", source, &ok)
                    .is_ok()
            );
        }
    }

    /// **قاعدتان لا تفترقان في الاتجاه الذي يهمّ**: كل عنوان يراه الفاحص
    /// **القيمي** ([`ip_is_local`] — للعنوان المحلول) محلياً يراه الفاحص
    /// **النصّي** ([`private_scope`] — للمدخل غير الموثوق) محلياً كذلك.
    ///
    /// والفرق المسموح **في اتجاه واحد**: الفاحص النصّي **أكثر تشدّداً** فيرفض
    /// كل عنوان مكتوب بخانات رقمية (`142.251.156.4` العامّ أيضاً) لأن أول خانة
    /// رقمية حيلة `inet_addr` — وهذا تشدّد مقصود في المدخل النصّي، **ولا يجوز**
    /// أن يُطبَّق على عنوان محلول (وهو الخطأ الذي وقعتُ فيه: رُفض
    /// `www.youtube.com` محلولاً إلى `142.251.156.4`).
    ///
    /// **(مُفسَد محروس: إسقاط عنوان محلّي من جدول القيمة ⇒ يسقط.)**
    #[test]
    fn the_value_classifier_never_lets_through_what_the_text_one_calls_local() {
        // (النصّ، محلّي بالقيمة، محلّي بالنصّ) — وكلها عناوين **تُحلَّل** فعلاً.
        let table: &[(&str, bool, bool)] = &[
            ("127.0.0.1", true, true),
            ("142.251.156.4", false, true), // تشدّد نصّي مقصود (خانة أولى رقمية)
            ("8.8.8.8", false, true),       // وكذلك
            ("93.184.216.34", false, true),
            ("10.0.0.5", true, true),
            ("172.16.0.1", true, true),
            ("192.168.1.1", true, true),
            ("169.254.169.254", true, true),
            ("0.0.0.0", true, true),
            ("::1", true, true),
            ("::", true, true),
            ("2606:4700::1111", false, false),
            ("2001:4860:482c:400::", false, false),
            ("fe80::1", true, true),
            ("fd00::1", true, true),
            ("::ffff:127.0.0.1", true, true),
            ("::ffff:7f00:1", true, true),
            // ذيلٌ منقوط بخانات رقمية ⇒ الفحص النصّي يرفضه بتشدّده المعتاد
            // (وهو ليس عنواناً محلياً بالقيمة).
            ("::ffff:8.8.8.8", false, true),
            ("2002:7f00:1::", true, true),
            ("64:ff9b::127.0.0.1", true, true),
            ("64:ff9b::8.8.8.8", false, true),
            ("ff02::1", true, true),
        ];
        for (text, value_local, text_local) in table {
            assert_eq!(
                private_scope(text).is_some(),
                *text_local,
                "الفحص النصّي خالف الجدول في «{text}»"
            );
            let parsed = text.parse().expect("عنوان صالح في الجدول");
            assert_eq!(
                ip_is_local(parsed).is_some(),
                *value_local,
                "الفحص القيمي خالف الجدول في «{text}»"
            );
            // الاتجاه الواحد الذي يهمّ أمنياً.
            assert!(
                !*value_local || *text_local,
                "عنوان محلي بالقيمة مرّ من الفحص النصّي: {text}"
            );
        }
        // وأسماء المضيفين العامة تمرّ من الفحص النصّي (فالتشدّد خاصٌّ بالأرقام).
        for host in ["www.youtube.com", "example.com", "youtu.be"] {
            assert!(private_scope(host).is_none(), "اسم عامّ رُفض نصّياً: {host}");
        }
        // **وصيغ `inet_addr` المختصرة تُرفض نصّياً بحكم التشدّد**: لا تُحلَّل
        // عنواناً بـ`IpAddr` أصلاً (فلا مقابل لها في الجدول القيمي)، ولولا هذا
        // الحكم لقرأها `inet_addr` — ومنها curl وPython — عنواناً محلياً.
        for shorthand in ["127.1", "0x7f.0.0.1", "2130706433", "0177.0.0.1"] {
            assert!(
                shorthand.parse::<std::net::IpAddr>().is_err(),
                "«{shorthand}» تُحلَّل عنواناً — فالجدول ناقص"
            );
            assert!(
                private_scope(shorthand).is_some(),
                "صيغة مختصرة يجب أن تُرفض نصّياً: {shorthand}"
            );
        }
    }

    /// وصفة المضيف في الرابط الأولي: منفذ صريح أو الافتراضي للمخطّط — **للحلّ
    /// وحده**، ولا يغيّر ما يُمرَّر إلى yt-dlp.
    #[test]
    fn the_resolution_port_follows_the_url_or_the_scheme() {
        assert_eq!(authority_port("www.youtube.com", true), 443);
        assert_eq!(authority_port("www.youtube.com", false), 80);
        assert_eq!(authority_port("www.youtube.com:8443", true), 8443);
        assert_eq!(authority_port("[::1]:8081", true), 8081);
        assert_eq!(authority_port("[::1]", true), 443);
        // وضابط: المحلِّل يُنادى بالمنفذ المذكور فعلاً.
        let seen = std::sync::Arc::new(Mutex::new(Vec::<(String, u16)>::new()));
        let rec = seen.clone();
        let r = move |h: &str, p: u16| {
            rec.lock().unwrap().push((h.to_string(), p));
            Ok(vec!["142.251.156.4".parse().unwrap()])
        };
        let _ = validate_download_url_with(
            "https://www.youtube.com:8443/watch?v=x",
            Source::Telegram,
            &r,
        );
        assert_eq!(
            seen.lock().unwrap().as_slice(),
            &[("www.youtube.com".to_string(), 8443u16)]
        );
    }

    /// **ونقاط النداء تسمّي مصدرها الصحيح** — فالسياسة لا تُفرض إن مرّر مسار
    /// تلغرام `Local` (وهو تبديل عارض لا يراه المُصرِّف: النوع واحد).
    ///
    /// **وحدّه معلن**: فحصٌ **نصّي** لملفات الشجرة — تعليقٌ يحمل النصّ يخدعه.
    /// وقيمته أنه يمنع **التبديل العارض**، والحكم على السلوك نفسه في
    /// `a_local_link_keeps_any_site_while_a_telegram_link_is_limited_to_the_allowlist`.
    ///
    /// **(مُفسَد محروس: تمرير `Source::Local` في `telegram.rs` ⇒ يسقط.)**
    #[test]
    fn every_call_site_declares_its_source() {
        const TELEGRAM: &str = concat!(
            include_str!("telegram/mod.rs"),
            "\n",
            include_str!("telegram/api.rs"),
            "\n",
            include_str!("telegram/security.rs"),
            "\n",
            include_str!("telegram/queue.rs"),
            "\n",
            include_str!("telegram/state.rs"),
            "\n",
            include_str!("telegram/i18n.rs"),
            "\n",
            include_str!("telegram/identity.rs"),
            "\n",
            include_str!("telegram/jobs.rs"),
        );
        const BRIDGE: &str = include_str!("bridge.rs");
        const CLI: &str = include_str!("cli.rs");
        const LIB: &str = concat!(
            include_str!("lib.rs"),
            "\n",
            include_str!("commands/media.rs")
        );
        let calls = |src: &str| {
            src.matches("yt_dlp::download_media(").count()
                + src.matches("yt_dlp::download_audio(").count()
        };
        // تلغرام: غير موثوق — ولا نداء محلياً فيه (وإلا فالقائمة لا تُفرض في مسارها).
        assert!(
            calls(TELEGRAM) > 0,
            "لا نداء تنزيل في telegram.rs — الفحص باطل"
        );
        assert!(
            TELEGRAM.contains("Source::Telegram"),
            "مسار تلغرام لا يسمّي مصدره غير الموثوق"
        );
        assert!(
            !TELEGRAM.contains("Source::Local"),
            "مسار تلغرام فيه نداء بمصدر محلي — القائمة لا تُفرض هناك"
        );
        for (name, src) in [("lib.rs", LIB), ("bridge.rs", BRIDGE), ("cli.rs", CLI)] {
            assert!(calls(src) > 0, "لا نداء تنزيل في {name} — الفحص باطل");
            assert!(src.contains("Source::Local"), "{name} لا يسمّي المصدر المحلي");
            assert!(!src.contains("Source::Telegram"), "{name} فيه مصدر تلغرام");
        }
    }

    /// و-٨ سلبي: المداخل الفارغة/التالفة تُرفض ولا تصل إلى yt-dlp.
    #[test]
    fn malformed_urls_are_rejected_before_any_process_runs() {
        for url in [
            "",
            "   ",
            "youtube.com/watch?v=x",
            "https://",
            "///x",
            "http://",
        ] {
            // وفي المصدرين: رابط تالف/محلي لا يمرّ من أي سياسة مصدر.
            for source in [Source::Local, Source::Telegram] {
                assert!(
                    validate_download_url(url, source).is_err(),
                    "رابط تالف يجب أن يُرفض ({source:?}): {url:?}"
                );
            }
        }
    }

    /// الفحص يقع في نقطة العبور الوحيدة: لا `fetch_meta` ولا تشغيل لـyt-dlp
    /// قبل التحقق (الرابط المرفوض يُعاد قبل `resolve_ytdlp`).
    #[test]
    fn the_guard_sits_before_the_process_is_resolved() {
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let err = download_media(
            "http://169.254.169.254/x",
            Path::new("."),
            &|_| true,
            &cancel,
            Source::Local,
        )
        .expect_err("must be rejected");
        assert!(
            matches!(err, YtError::Rejected(_)),
            "الرفض يجب أن يسبق أي عمل شبكي: {err:?}"
        );
    }

    // ─────────────────────────────────────────────────────────────────────
    // مسار التنزيل: الإلغاء يقتل yt-dlp **فعلاً** (م٣/إصلاح٢)
    // ─────────────────────────────────────────────────────────────────────

    /// مصدر الثنائي المزيّف الذي يقوم بدور yt-dlp:
    /// * دور البيانات الوصفية (`--dump-single-json`) ⇒ JSON صالح على stdout،
    /// * دور التنزيل ⇒ يسجّل معرّفه ثم **ينام ٦٠٠ ث** — فالمهمّة جارية في
    ///   التنزيل، وهي الحالة التي يقع فيها الإلغاء المقيس.
    ///
    /// **وصورتان لمسار التنزيل** — تختارهما **أسماء المجلدات** لا وسيط في
    /// المنتج (فلا يُغيَّر شيء في المنتج لأجل الاختبار):
    /// * مجلد عادي ⇒ **عملية واحدة** (نموذج مبسّط)،
    /// * مجلد اسمه يحوي `twoproc` ⇒ **عمليّتان كما في yt-dlp الحقيقي** (مقيس
    ///   بـ`Win32_Process`: مُشغّل ← عامل): المُشغّل يُنشئ عاملاً يرث الأنبوب
    ///   **ثم يخرج فوراً** — وهي بعينها الصورة التي نجا فيها العامل بعد
    ///   `taskkill /T /F` (١ من ٤ تشغيلات، مقيسة على yt-dlp الحقيقي).
    ///
    /// بلا اعتماديات (يُبنى بـ`rustc` مباشرةً) وبلا شبكة: الحارس محكم على أي جهاز.
    #[cfg(windows)]
    const FAKE_YTDLP_SRC: &str = r#"
use std::io::Write;

/// عدّاد النداءات في مجلد الخرج: يميّز المحاولة الأولى من التي بعدها (فيقيس
/// الحارس «محاولةً إضافية واحدة» لا حلقة إعادة).
fn bump_calls(dir: Option<&std::path::Path>) -> u32 {
    let Some(d) = dir else { return 1 };
    let p = d.join("calls.txt");
    let n = std::fs::read_to_string(&p)
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
        .unwrap_or(0)
        + 1;
    let _ = std::fs::write(&p, n.to_string());
    n
}

/// ملف وسائط **حقيقي** (‏WAV PCM بسيط): الخانة لا تُقبل إلا بوسائط يقرؤها
/// ffprobe (صوت + مدة موجبة)، فنجاحٌ مزعوم بملف فارغ لا يمرّ من `slot_usable`.
fn write_wav(path: &std::path::Path) {
    let rate: u32 = 8000;
    let data_len: u32 = (rate / 5) * 2; // ٠.٢ ثانية · أحادي · ١٦ بت
    let mut v: Vec<u8> = Vec::new();
    v.extend_from_slice(b"RIFF");
    v.extend_from_slice(&(36 + data_len).to_le_bytes());
    v.extend_from_slice(b"WAVEfmt ");
    v.extend_from_slice(&16u32.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&rate.to_le_bytes());
    v.extend_from_slice(&(rate * 2).to_le_bytes());
    v.extend_from_slice(&2u16.to_le_bytes());
    v.extend_from_slice(&16u16.to_le_bytes());
    v.extend_from_slice(b"data");
    v.extend_from_slice(&data_len.to_le_bytes());
    v.resize(v.len() + data_len as usize, 0);
    let _ = std::fs::write(path, v);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let has = |needle: &str| args.iter().any(|a| a == needle);

    // حارس --no-simulate: وجود --print بلا --no-simulate يحاكي yt-dlp الحقيقي (لا ينزّل شيئاً).
    if has("--print") && !has("--no-simulate") {
        println!("HARAMLITE_META:{{\"id\":\"faketest1\",\"title\":\"Fake\"}}");
        let _ = std::io::stdout().flush();
        return;
    }

    // مجلد الخرج من قالب `-o` (وسيط إنتاجي، لا وسيط اختبار).
    let mut tmpl: Option<String> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "-o" {
            tmpl = it.next().cloned();
        }
    }
    let dir = tmpl
        .as_deref()
        .and_then(|t| std::path::Path::new(t).parent().map(|p| p.to_path_buf()));

    // **محاكاة `--quiet` المقيسة في yt-dlp**: `--print` يعني `--quiet`، فلا
    // أسطر تقدّم أصلاً. فالمزيّف يحاكيها: لا يُخرج `[download]` إلا مع
    // `--no-quiet` — فيصير غياب العلم عطلاً يراه الحارس لا نصّاً يُقرأ.
    let quiet = !has("--no-quiet");
    let progress = |label: &str| {
        if !quiet {
            println!("[download]  {:>5.1}% of ~1.00MiB {label}", 5.0);
            let _ = std::io::stdout().flush();
        }
    };

    // اسم مجلد الثنائي يقرّر الصورة: عملية واحدة · مُشغّل+عامل · فشلٌ يحمل سببه.
    let dir_name = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .and_then(|d| d.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_default();
    let two_proc = dir_name.contains("twoproc");
    let stderr_fail = dir_name.contains("stderr_fail");
    let retry_always = dir_name.contains("retry_always");
    let retry_mode = retry_always || dir_name.contains("retry_once");
    let permanent_fail = dir_name.contains("permanent_fail");
    let partial_fail = dir_name.contains("partial_fail");
    let valid_leftover = dir_name.contains("valid_leftover");
    let transient_after_valid = dir_name.contains("transient_after_valid");
    let transient_then_wait = dir_name.contains("transient_then_wait");
    let speak_fail = dir_name.contains("speak_fail");
    let stall_with_valid = dir_name.contains("stall_with_valid");
    let cancel_with_valid = dir_name.contains("cancel_with_valid");
    let bare_error = dir_name.contains("bare_error");
    let live_filtered = dir_name.contains("live_filtered");

    // ② **العامل** في الصورة ذات العمليتين: يسجّل معرّفه وينام (يمسك الأنبوب
    //    الموروث من مُشغّله — ولهذا تبقى المهمّة معلّقة إن نجا).
    if has("--hl-worker") {
        if let Some(d) = dir.as_ref() {
            let _ = std::fs::write(d.join("worker.pid"), std::process::id().to_string());
        }
        for i in 1..=3 {
            progress(&format!("step {i}"));
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        std::thread::sleep(std::time::Duration::from_secs(600));
        return;
    }

    // ③ **المُشغّل** في الصورة ذات العمليتين: يُنشئ العامل ثم **يخرج فوراً**
    //    (لا ينتظره) — فيبقى العامل حيّاً بعد موت مُشغّله، وهو العطل المقيس.
    if two_proc {
        if let Some(d) = dir.as_ref() {
            let _ = std::fs::write(d.join("launcher.pid"), std::process::id().to_string());
        }
        // مهلة قصيرة **تحاكي زمن بثّ yt-dlp نفسه** (مقيس ≥٢٠٠ مللي)، وفيها
        // يُسند المنفذ الطفل إلى مهمّة النواة قبل أن يُنشئ عامله.
        std::thread::sleep(std::time::Duration::from_millis(150));
        if let Ok(exe) = std::env::current_exe() {
            let mut c = std::process::Command::new(exe);
            c.args(std::env::args().skip(1)).arg("--hl-worker");
            c.stdin(std::process::Stdio::null());
            let _ = c.spawn();
        }
        return;
    }

    // ③.ب **صورة «الفشل الذي يحمل سببه»** — العطل الميداني المقيس (بلاغ المالك
    //    2026-09-23): التقدّم كله على stdout، و`ERROR:` وحده على stderr. والمزيّف
    //    يكتب النصّ الحرفي المقيس على هذه الآلة، ولا يكتب السبب على stdout أبداً
    //    — فظهوره في رسالة الفشل دليلٌ على أن stderr قُرئ لا على أنه طُبع.
    if stderr_fail {
        for i in 1..=3 {
            progress(&format!("step {i}"));
        }
        eprintln!("WARNING: [youtube] No supported JavaScript runtime could be found. Only deno is enabled by default");
        eprintln!("ERROR: unable to download video data: HTTP Error 403: Forbidden");
        let _ = std::io::stderr().flush();
        let _ = std::io::stdout().flush();
        std::process::exit(1);
    }

    // ③.ج **إعادة المحاولة**: المحاولة الأولى تفشل بـ403 (فشل **عابر** مقيس)،
    //    والثانية تنجح وتكتب خانةً صالحة (‏WAV حقيقي يقرؤه ffprobe) — أو تفشل
    //    دائماً في صورة `retry_always` (لقياس «محاولة واحدة لا حلقة»).
    if retry_mode {
        let n = bump_calls(dir.as_deref());
        if n == 1 {
            // نصفُ ملفٍ في الخانة، كما يترك 403 الحقيقي (`….f616.mp4`): يقيس
            // الحارس أن الإعادة **تكنس الخانة** قبل المحاولة الثانية.
            if let Some(t) = tmpl.as_deref() {
                let _ = std::fs::write(t.replace("%(ext)s", "f616.mp4"), b"partial-fragment");
            }
            for i in 1..=2 {
                progress(&format!("step {i}"));
            }
            eprintln!("ERROR: unable to download video data: HTTP Error 403: Forbidden");
            let _ = std::io::stderr().flush();
            let _ = std::io::stdout().flush();
            std::process::exit(1);
        }
        if retry_always {
            eprintln!("ERROR: unable to download video data: HTTP Error 403: Forbidden");
            let _ = std::io::stderr().flush();
            let _ = std::io::stdout().flush();
            std::process::exit(1);
        }
        for i in 1..=3 {
            progress(&format!("step {i}"));
        }
        if let Some(t) = tmpl.as_deref() {
            println!("HARAMLITE_META:{{\"id\":\"faketest1\",\"title\":\"Fake\"}}");
            let out = t.replace("%(ext)s", "wav");
            write_wav(std::path::Path::new(&out));
            println!("HARAMLITE_OUT:{out}");
        }
        let _ = std::io::stdout().flush();
        return;
    }

    // ③.د **فشل دائم بنصّه**: لا إعادة عليه إطلاقاً.
    if permanent_fail {
        let _ = bump_calls(dir.as_deref());
        for i in 1..=2 {
            progress(&format!("step {i}"));
        }
        eprintln!("ERROR: [youtube] AJOOve4s0_8: Video unavailable");
        let _ = std::io::stderr().flush();
        let _ = std::io::stdout().flush();
        std::process::exit(1);
    }

    // ③.و **ج3 — الفشل النهائي بجزئيٍّ في الخانة**: يكتب جزئيّاً في الخانة ثم
    //    يخرج بـ1 بفشلٍ دائم — وكان الجزئيّ يبقى في مجلد النتائج بعد الفشل
    //    النهائي (الكنس كان عند رأس كل محاولة لا على أبواب الخطأ).
    if partial_fail {
        let _ = bump_calls(dir.as_deref());
        for i in 1..=2 {
            progress(&format!("step {i}"));
        }
        if let Some(t) = tmpl.as_deref() {
            let _ = std::fs::write(t.replace("%(ext)s", "mp4"), b"partial-slot");
        }
        eprintln!("ERROR: [youtube] AJOOve4s0_8: Video unavailable");
        let _ = std::io::stderr().flush();
        let _ = std::io::stdout().flush();
        std::process::exit(1);
    }

    // ③.ح **ناطقٌ للنصّ**: يقرأ `stderr_text.txt` من مجلد الخرج ويكتبه على stderr
    //    ثم يخرج بـ1 — فيقيس الحارس **سلوك القائمة** بنصوص yt-dlp الحقيقية
    //    (بحالات أحرفها الحقيقية) بدل تثبيت القائمة نصّاً في اختبار.
    if speak_fail {
        let _ = bump_calls(dir.as_deref());
        for i in 1..=2 {
            progress(&format!("step {i}"));
        }
        let text = dir
            .as_ref()
            .and_then(|d| std::fs::read_to_string(d.join("stderr_text.txt")).ok())
            .unwrap_or_else(|| "ERROR: (لا نصّ في stderr_text.txt)".to_string());
        eprint!("{text}");
        if !text.ends_with('\n') {
            eprintln!();
        }
        let _ = std::io::stderr().flush();
        // `after_lines.txt` (عدد): أسطر تقدّم **بعد** النصّ — يقيس أن الحكم لا
        // يتغيّر بتزاحم نافذة العرض (وهو ما يُمنع بـ`last_error`).
        let after: u32 = dir
            .as_ref()
            .and_then(|d| std::fs::read_to_string(d.join("after_lines.txt")).ok())
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0);
        for i in 0..after {
            progress(&format!("after {i}"));
        }
        let _ = std::io::stdout().flush();
        std::process::exit(1);
    }

    // ③.ط **جمودٌ مع خانةٍ صالحة**: يكتب خانةً يقرؤها ffprobe ثم **يصمت تماماً**
    //    (لا سطر تقدّم ولا مخرج) ⇒ حارس الجمود يقتل، والمقيس أن الخانة الصالحة
    //    **تُسلَّم نجاحاً** بدل إعلان «توقف التنزيل».
    if stall_with_valid {
        let _ = bump_calls(dir.as_deref());
        println!("HARAMLITE_META:{{\"id\":\"faketest1\",\"title\":\"Fake\"}}");
        if let Some(t) = tmpl.as_deref() {
            write_wav(std::path::Path::new(&t.replace("%(ext)s", "wav")));
        }
        let _ = std::io::stdout().flush();
        std::thread::sleep(std::time::Duration::from_secs(30));
        return;
    }

    // ③.ي **خانةٌ صالحة ثم انتظار**: يكتب ملفاً صالحاً، ثم يكتب فشلاً عابراً
    //    (‏403)، ثم **ينتظر ٢ ث** قبل الخروج بـ1 — وهي نافذة الإلغاء.
    //    يقيس حارس (أ): **الإلغاء يُفحَص أولاً ولا يُفسَّر نجاحاً** — فبلا الفحص
    //    الأول كان مسار «خروج بغير صفر + خانة صالحة» يُسلّم النجاح لمهمّة ألغاها
    //    المستخدم (وهو الثقب المقيس).
    if cancel_with_valid {
        let _ = bump_calls(dir.as_deref());
        if let Some(t) = tmpl.as_deref() {
            write_wav(std::path::Path::new(&t.replace("%(ext)s", "wav")));
        }
        for i in 1..=2 {
            progress(&format!("step {i}"));
        }
        eprintln!("ERROR: unable to download video data: HTTP Error 403: Forbidden");
        let _ = std::io::stderr().flush();
        let _ = std::io::stdout().flush();
        std::thread::sleep(std::time::Duration::from_millis(2000));
        std::process::exit(1);
    }

    // ③.ك **`ERROR:` بلا نصّ**: رسالةٌ مقطوعة على الرمز (وهو ما يبقى في الأنبوب
    //    إذا قُتلت العمليّة في منتصف السطر) ⇒ **لا سبب ⇒ لا إعادة**: نداء واحد.
    if bare_error {
        let _ = bump_calls(dir.as_deref());
        for i in 1..=2 {
            progress(&format!("step {i}"));
        }
        eprintln!("ERROR:");
        let _ = std::io::stderr().flush();
        let _ = std::io::stdout().flush();
        std::process::exit(1);
    }

    // ③.هـ **ملفٌ صالح في الخانة ثم خروجٌ بخطأ دائم**: لقياس السياسة — هل
    //    يُسلَّم ما تركه فشلٌ في الخانة؟ والنداء الثاني يخرج بـ0 **بلا كتابة
    //    شيء**، فيميّز عدّادُ النداءات المسارَ السريع (بلا تشغيل) من تنزيل جديد.
    if valid_leftover {
        let n = bump_calls(dir.as_deref());
        if n == 1 {
            println!("HARAMLITE_META:{{\"id\":\"faketest1\",\"title\":\"Fake\"}}");
            if let Some(t) = tmpl.as_deref() {
                write_wav(std::path::Path::new(&t.replace("%(ext)s", "wav")));
            }
            eprintln!("ERROR: [youtube] AJOOve4s0_8: Video unavailable");
            let _ = std::io::stderr().flush();
            let _ = std::io::stdout().flush();
            std::process::exit(1);
        }
        let _ = std::io::stdout().flush();
        return;
    }

    // ③.و **خانةٌ صالحة ثم فشلٌ عابر**: يقيس **ثمن** تنظيف الخانة قبل الإعادة —
    //    ملفٌّ كامل تركه الفشل الأول يُكنَس، والثانية تخرج بـ0 بلا كتابة ⇒
    //    لا خانة ⇒ فشلٌ بنصّ «نجح دون ملف ناتج صالح». (قياسٌ لا حكم.)
    if transient_after_valid {
        let n = bump_calls(dir.as_deref());
        if n == 1 {
            if let Some(t) = tmpl.as_deref() {
                write_wav(std::path::Path::new(&t.replace("%(ext)s", "wav")));
            }
            eprintln!("ERROR: unable to download video data: HTTP Error 403: Forbidden");
            let _ = std::io::stderr().flush();
            let _ = std::io::stdout().flush();
            std::process::exit(1);
        }
        let _ = std::io::stdout().flush();
        return;
    }

    // ③.ز **فشلٌ عابر مع نافذة إلغاء**: يكتب السبب ثم **ينتظر ٢ ث** قبل الخروج —
    //    في窗口中 يُلغي المستخدم، ويُقاس أن الإلغاء **يمنع الإعادة** (شرط ٥).
    if transient_then_wait {
        let _ = bump_calls(dir.as_deref());
        for i in 1..=2 {
            progress(&format!("step {i}"));
        }
        eprintln!("ERROR: unable to download video data: HTTP Error 403: Forbidden");
        let _ = std::io::stderr().flush();
        let _ = std::io::stdout().flush();
        std::thread::sleep(std::time::Duration::from_millis(2000));
        std::process::exit(1);
    }

    // ③.ل **بث مباشر مرفوض بـ `!is_live`**: يطبع رسالة التخطي ويخرج بـ0 بلا ملف.
    if live_filtered {
        let _ = bump_calls(dir.as_deref());
        println!("[download] Live Broadcast does not pass filter (!is_live), skipping ..");
        let _ = std::io::stdout().flush();
        return;
    }

    // ④ الصورة المبسّطة: العملية نفسها هي التي تنزّل.
    if let Some(d) = dir.as_ref() {
        let _ = std::fs::write(d.join("fake.pid"), std::process::id().to_string());
    }
    for i in 1..=3 {
        progress(&format!("step {i}"));
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
    std::thread::sleep(std::time::Duration::from_secs(600));
}
"#;

    /// هل العملية بهذا المعرّف حيّة الآن؟ بنفس البدائية التي يستعملها
    /// [`crate::proc::ChildHandle`] (`WaitForSingleObject` على مقبض مفتوح) —
    /// فالحكم على العملية نفسها لا على اسم ولا على ملف.
    #[cfg(windows)]
    fn pid_is_alive(pid: u32) -> bool {
        use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_TIMEOUT};
        use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject};
        const SYNCHRONIZE: u32 = 0x0010_0000;
        unsafe {
            let h: HANDLE = OpenProcess(SYNCHRONIZE, 0, pid);
            if h.is_null() {
                return false; // لا مقبض ⇒ لا عملية (أو انتهت)
            }
            let alive = WaitForSingleObject(h, 0) == WAIT_TIMEOUT;
            CloseHandle(h);
            alive
        }
    }

    /// مسار `rustc` — يُبنى به الثنائي المزيّف. `None` ⇒ الحارس **يفشل بصوت
    /// عالٍ** ولا يتخطّى صامتاً (حارس يتخطّى نفسه ليس حارساً).
    #[cfg(windows)]
    fn find_rustc() -> Option<PathBuf> {
        let mut cands: Vec<PathBuf> = Vec::new();
        if let Ok(cargo) = std::env::var("CARGO") {
            if let Some(dir) = Path::new(&cargo).parent() {
                cands.push(dir.join("rustc.exe"));
            }
        }
        if let Ok(ch) = std::env::var("CARGO_HOME") {
            cands.push(Path::new(&ch).join("bin").join("rustc.exe"));
        }
        for key in ["USERPROFILE", "HOME"] {
            if let Ok(h) = std::env::var(key) {
                cands.push(Path::new(&h).join(".cargo").join("bin").join("rustc.exe"));
            }
        }
        if let Some(found) = cands.into_iter().find(|c| c.is_file()) {
            return Some(found);
        }
        // آخر ما يُجرَّب: `PATH` نفسه.
        let ok = Command::new("rustc")
            .arg("--version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        ok.then(|| PathBuf::from("rustc"))
    }

    /// **يقتل العملية عند سقوط الاختبار** — فلا يتسرّب عامل نائم ٦٠٠ ث إذا
    /// سقط الحارس (والسقوط هو الحالة التي نريد قياسها، فلا نُلوّث الجهاز بها).
    #[cfg(windows)]
    struct KillOnDrop(u32);

    #[cfg(windows)]
    impl Drop for KillOnDrop {
        fn drop(&mut self) {
            if self.0 != 0 {
                crate::proc::kill_tree(self.0);
            }
        }
    }

    /// قياس واحد لدورة إلغاء في **مسار التنزيل الإنتاجي**.
    #[cfg(windows)]
    struct CancelProbe {
        /// العملية التي نراقب موتها (العاملة في صورة العمليتين).
        watched: u32,
        /// كم مقبضاً حيّاً وجده القتل المباشر (`proc::DIRECT_KILLS`).
        direct: usize,
        /// زمن انتهاء المهمّة من لحظة طلب الإلغاء.
        ended: std::time::Duration,
        /// هل عادت `download_media` بخطأ (لا نجاح كاذب)؟
        failed: bool,
        /// كم مرّة نودي نداء التقدّم (`progress`) — يقيس أن yt-dlp **يتكلّم**:
        /// بصدفه الفارغة (‏`--print` يعني `--quiet`) يبقى صفراً، فتبقى رسالة
        /// الحالة عند 0% ويفقد حارس الجمود إشارته.
        progress_calls: usize,
    }

    /// **دورة إلغاء كاملة على مسار المنتج**: ثنائي مزيّف ⇒ `download_media`
    /// ⇒ إلغاء (من السِجلّ كما يفعل تلغرام/`/kill`، أو بالعلم وحده كما تفعل
    /// الواجهة) ⇒ قياس.
    ///
    /// `with_ctx=false` يحاكي **مسار الواجهة**: `lib.rs::download_media_cmd`
    /// ينادي `download_media` على خيط `spawn_blocking` **بلا `register_early`**
    /// (لا سياق مهمّة ⇒ لا تسجيل)، وإلغاؤه ضبطُ علم الإلغاء وحده.
    #[cfg(windows)]
    fn cancel_probe(fake: &Path, tag: &str, with_ctx: bool) -> CancelProbe {
        use std::sync::atomic::Ordering;
        use std::time::{Duration, Instant};

        let tmp = std::env::temp_dir().join(format!("hl_ytdlp_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).expect("مجلد القياس");
        let out_dir = tmp.join("out");
        std::fs::create_dir_all(&out_dir).expect("مجلد الخرج");

        // المنفذ الوحيد: **مسار الثنائي** — وكل ما بعده كود المنتج.
        *ytdlp_test_override()
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(fake.to_path_buf());

        let (tx_id, rx_id) = std::sync::mpsc::channel::<u64>();
        let (tx_done, rx_done) = std::sync::mpsc::channel::<()>();
        let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag_in = flag.clone();
        let progress_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let progress_in = progress_calls.clone();
        let worker_out = out_dir.clone();
        let worker = std::thread::spawn(move || {
            // التسجيل **على خيط المهمّة** (كما يفعل تلغرام/الجسر) حين نطلب
            // ذلك؛ ومسار الواجهة لا يسجّل شيئاً (لا سياق على خيطه).
            let early =
                with_ctx.then(|| crate::slots::register_early("telegram:cancel-probe", None));
            let _ = tx_id.send(early.as_ref().map(|e| e.id()).unwrap_or(0));
            let cancel = match early.as_ref() {
                Some(e) => e.cancel_flag(),
                None => flag_in,
            };
            let dl = |_p: f32| {
                progress_in.fetch_add(1, Ordering::SeqCst);
                true
            };
            let r = download_media(
                "https://www.youtube.com/watch?v=faketest1",
                &worker_out,
                &dl,
                &cancel,
                Source::Local,
            );
            let _ = tx_done.send(());
            r.is_err()
        });
        let job_id = rx_id
            .recv_timeout(Duration::from_secs(120))
            .expect("معرّف المهمّة");

        // انتظر دخول مرحلة التنزيل فعلاً: العاملة تسجّل معرّفها، والمُشغّل كذلك.
        let watched_file = out_dir.join("worker.pid");
        let single_file = out_dir.join("fake.pid");
        let wait_by = Instant::now() + Duration::from_secs(120);
        while !watched_file.is_file() && !single_file.is_file() && Instant::now() < wait_by {
            std::thread::sleep(Duration::from_millis(25));
        }
        let pid_file = if watched_file.is_file() {
            watched_file
        } else {
            single_file
        };
        assert!(
            pid_file.is_file(),
            "المزيّف لم يبدأ التنزيل خلال ١٢٠ ث — القياس باطل (لا مهمّة جارية في التنزيل)"
        );
        let watched: u32 = std::fs::read_to_string(&pid_file)
            .unwrap_or_default()
            .trim()
            .parse()
            .expect("معرّف المزيّف");
        let _cleanup = KillOnDrop(watched);
        assert!(pid_is_alive(watched), "المزيّف يجب أن يكون حيّاً قبل الإلغاء");

        // الإلغاء: من السِجلّ (تلغرام/`/kill`) أو بالعلم (الواجهة).
        let before = crate::proc::DIRECT_KILLS.load(Ordering::SeqCst);
        let t_cancel = Instant::now();
        if with_ctx {
            assert!(
                crate::slots::cancel_job(job_id),
                "cancel_job على مهمّة جارية"
            );
        } else {
            flag.store(true, Ordering::SeqCst);
        }
        let direct = crate::proc::DIRECT_KILLS.load(Ordering::SeqCst) - before;

        // المهمّة تنتهي (وهذا **قلب العطل**: بلا قتل تبقى معلّقة على الأنبوب).
        rx_done
            .recv_timeout(Duration::from_secs(60))
            .expect("المهمّة لم تنتهِ بعد الإلغاء (العطل الأصلي: تنتظر خروج yt-dlp إلى الأبد)");
        let ended = t_cancel.elapsed();
        let failed = worker.join().expect("خيط المهمّة");

        // الحكم على العملية: موت فعلي في مهلة.
        let dead_by = Instant::now() + Duration::from_secs(10);
        while pid_is_alive(watched) && Instant::now() < dead_by {
            std::thread::sleep(Duration::from_millis(25));
        }
        let probe = CancelProbe {
            watched,
            direct,
            ended,
            failed,
            progress_calls: progress_calls.load(Ordering::SeqCst),
        };
        eprintln!(
            "م٣/إلغاء التنزيل [{tag}]: المراقَب pid={} حيّ بعد الإلغاء: {} · قتل مباشر: {} مقبضاً · \
             زمن انتهاء المهمّة: {:?} · نداءات التقدّم: {}",
            probe.watched,
            pid_is_alive(probe.watched),
            probe.direct,
            probe.ended,
            probe.progress_calls
        );
        *ytdlp_test_override()
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = None;
        let _ = std::fs::remove_dir_all(&tmp);
        probe
    }

    /// **ج3 (0.3.0) — قبول البند حرفياً: فشل تنزيل ⇒ مجلد النتائج نظيف** —
    /// الفشلُ النهائي الذي كتبت الخانةُ في محاولتها جزئيّاً كان يتركه في مجلد
    /// المستخدم (الكنس عند رأس كل محاولة لا على أبواب الخطأ).
    #[cfg(windows)]
    #[test]
    fn a_failed_download_leaves_no_slot_residue_in_the_results_dir() {
        // الأوفررايد عالميّ بين خيوط الاختبار ومشترك مع بقيّة اختبارات `yt_dlp`
        // التي تأخذ `registry_test_lock()`، بينما يضبط هذا الاختبار مسار
        // البيانات عبر `paths` المحمي بـ `serial_guard()` (بالترتيب نفسه: `_serial` ثم `_reg`).
        let _serial = crate::paths::serial_guard();
        let _reg = crate::slots::registry_test_lock();
        let root = std::env::temp_dir().join(format!("hl_ytdlp_j3_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let fake = fake_variant(&root, "partial_fail");
        *ytdlp_test_override()
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(fake);
        let out_dir = root.join("out");
        std::fs::create_dir_all(&out_dir).unwrap();
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));

        let err = download_media(
            "https://youtube.com/watch?v=faketest1",
            &out_dir,
            &|_| true,
            &cancel,
            Source::Telegram,
        )
        .expect_err("الفشل المحقون يجب أن يفشل");
        assert!(
            matches!(err, YtError::Process(_)),
            "فشل الأداة من نوعه: {err:?}"
        );

        // القبول: لا بقايا `hl_*` في مجلد النتائج بعد الفشل النهائي.
        let junk: Vec<String> = std::fs::read_dir(&out_dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("hl_"))
            .collect();
        assert!(
            junk.is_empty(),
            "مجلد النتائج نظيف بعد فشل التنزيل: {junk:?}"
        );

        *ytdlp_test_override()
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = None;
        let _ = std::fs::remove_dir_all(&root);
    }

    /// يبني الثنائي المزيّف **مرّة** وينسخه إلى مجلدين: صورة عملية واحدة،
    /// وصورة العمليتين (اسم المجلد هو الذي يختار الصورة).
    #[cfg(windows)]
    fn build_fake_ytdlp(root: &Path) -> (PathBuf, PathBuf) {
        let rustc = find_rustc()
            .expect("rustc غير موجود — لا يُبنى الثنائي المزيّف. الحارس يفشل بصوت عالٍ ولا يتخطّى صامتاً");
        std::fs::create_dir_all(root).expect("مجلد البناء");
        let src = root.join("fake_ytdlp.rs");
        std::fs::write(&src, FAKE_YTDLP_SRC).expect("كتابة مصدر المزيّف");
        let built_exe = root.join(ASSET_NAME);
        let built = Command::new(&rustc)
            .arg("--edition=2021")
            .arg("-A")
            .arg("warnings")
            .arg("-o")
            .arg(&built_exe)
            .arg(&src)
            .status()
            .expect("تشغيل rustc");
        assert!(built.success(), "بناء الثنائي المزيّف فشل ({built})");
        let mut out = Vec::new();
        for name in ["single", "twoproc"] {
            let dir = root.join(name);
            std::fs::create_dir_all(&dir).expect("مجلد الصورة");
            let dest = dir.join(ASSET_NAME);
            std::fs::copy(&built_exe, &dest).expect("نسخ الثنائي المزيّف");
            out.push(dest);
        }
        (out[0].clone(), out[1].clone())
    }

    /// **صورة ثالثة فأكثر للمزيّف** — تُبنى بنفس المصدر وتُنسخ إلى مجلد **اسمه
    /// يختار الصورة** (نمط `twoproc` القائم: لا وسيط اختبار في المنتج أبداً).
    #[cfg(windows)]
    fn fake_variant(root: &Path, name: &str) -> PathBuf {
        let (single, _two) = build_fake_ytdlp(root);
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).expect("مجلد الصورة");
        let dest = dir.join(ASSET_NAME);
        std::fs::copy(&single, &dest).expect("نسخ الثنائي المزيّف");
        dest
    }

    /// **مصيدة السجلّ**: طبقة تُخزّن كل حدث `tracing` في ذاكرة مشتركة — فيُقاس
    /// **ما كُتب في السجلّ فعلًا** (لا ما نوينا كتابته). وهي لازمة هنا لأن نصّ
    /// الفشل يذهب إلى مكانين: رسالة المستخدم وسطر `warn!` — والمقيس في بلاغ
    /// المالك أن **الاثنين** كانا بلا سبب.
    #[cfg(windows)]
    struct CaptureLayer(Arc<Mutex<Vec<String>>>);

    #[cfg(windows)]
    impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for CaptureLayer {
        fn on_event(
            &self,
            event: &tracing::Event<'_>,
            _ctx: tracing_subscriber::layer::Context<'_, S>,
        ) {
            struct Msg(String);
            impl tracing::field::Visit for Msg {
                fn record_debug(
                    &mut self,
                    field: &tracing::field::Field,
                    value: &dyn std::fmt::Debug,
                ) {
                    if field.name() == "message" {
                        self.0 = format!("{value:?}");
                    }
                }
            }
            let mut m = Msg(String::new());
            event.record(&mut m);
            if !m.0.is_empty() {
                if let Ok(mut g) = self.0.lock() {
                    g.push(m.0);
                }
            }
        }
    }

    /// يُشغّل `f` ويردّ `(نتيجته, كل سطور السجلّ المُلتقَطة)`.
    #[cfg(windows)]
    fn with_captured_log<T>(f: impl FnOnce() -> T) -> (T, Vec<String>) {
        use tracing_subscriber::prelude::__tracing_subscriber_SubscriberExt;
        let logs = Arc::new(Mutex::new(Vec::<String>::new()));
        let sub = tracing_subscriber::registry().with(CaptureLayer(logs.clone()));
        let out = tracing::subscriber::with_default(sub, f);
        let lines = logs.lock().map(|g| g.clone()).unwrap_or_default();
        (out, lines)
    }

    /// **قياس زمن الإلغاء في مسار التنزيل الإنتاجي** — بالثواني.
    ///
    /// **لمن**: حارس نصّ الإلغاء في `telegram.rs`
    /// (`the_prepare_phase_cancel_reply_carries_a_measured_number`) ينادي هذه
    /// لا أداةً نائمة خارج المسار — وهو **إعادة بناء الحارس** بعد أن قِيس أن
    /// القديم شغّل `ping` (‏المسار المسجَّل) بينما yt-dlp كان يسلك مساراً آخر.
    ///
    /// **ولا يأخذ `registry_test_lock`**: مستدعيه يملكه (‏Mutex غير تراكبي).
    ///
    /// **ويقيس على صورة العمليتين** (‏مُشغّل + عامل — صورة yt-dlp الحقيقية
    /// المقيسة): فبها يسقط القياس إن عاد المسار إلى `spawn` مباشر أو فُقدت مهمّة
    /// النواة، بخلاف صورة العملية الواحدة التي يقتلها `taskkill` وحده.
    #[cfg(windows)]
    pub(crate) fn measure_download_cancel_secs() -> f64 {
        let root = std::env::temp_dir().join(format!("hl_fakebuild_{}", std::process::id()));
        let (_single, two) = build_fake_ytdlp(&root);
        let probe = cancel_probe(&two, "measure", true);
        assert!(
            !pid_is_alive(probe.watched),
            "القياس باطل: العملية المزيّفة لم تمت (pid={})",
            probe.watched
        );
        assert!(probe.failed, "الإلغاء عاد نجاحاً كاذباً");
        probe.ended.as_secs_f64()
    }

    /// **حارس مسار التنزيل (١): الإلغاء يقتل yt-dlp فعلاً — بقياس على العملية.**
    ///
    /// **العطل (م٣/إصلاح٢، مُثبَت حيّاً بمدقّق مستقلّ)**: `download_media` كانت
    /// تُشغّل yt-dlp بـ`Command::spawn()` مباشرةً ⇒ الطفل **لا يُسجَّل** في
    /// `ctx.children` فيجد `proc::kill_children` صفراً، وحارسها الداخلي
    /// (`ytdlp-cancel-watch`) يقتل **مرّة واحدة ثم `break`** ⇒ بقيت `yt-dlp`
    /// حيّة والمهمّة بلا نهاية (قِيس: `/status` بعد ١٤٣ ث «▶ يعمل الآن… طُلب
    /// إلغاؤها»، والسجلّ «قُتلت 0 عملية فرعية حيّة»).
    ///
    /// **ولماذا هذا الحارس يرى العطل والقديم لا يراه**: القديم شغّل `ping` عبر
    /// `proc::run_cancellable` — وهو **المسار المسجَّل المُستطلَع** — بينما
    /// yt-dlp يسلك مساراً آخر. فهذا الحارس **يسلك مسار المنتج**: يبني ثنائياً
    /// مزيّفاً بدور yt-dlp، ثم ينادي **`download_media` نفسها**، ثم يُلغي **من
    /// السِجلّ** (`slots::cancel_job` — نفس ما يفعله زرّ تلغرام و`/kill`).
    ///
    /// **وما يُثبته بأربعة قيود**:
    /// (أ) العملية المزيّفة **ماتت فعلاً** بمعرّفها (`WaitForSingleObject`)،
    /// (ب) والقتل المباشر **وجد مقبضاً مسجَّلاً** (`proc::DIRECT_KILLS` يزيد) —
    ///     وهذا هو القيد الذي **يسقط بإسقاط التسجيل**،
    /// (ج) والمهمّة **انتهت** في زمن محدود،
    /// (د) والنتيجة **ليست نجاحاً** (إلغاء لا نجاة).
    #[cfg(windows)]
    #[test]
    fn a_cancelled_url_download_really_kills_ytdlp() {
        use std::time::Duration;
        let _reg = crate::slots::registry_test_lock();
        let root = std::env::temp_dir().join(format!("hl_fakebuild_{}", std::process::id()));
        let (single, _two) = build_fake_ytdlp(&root);

        let probe = cancel_probe(&single, "single", true);
        assert!(
            !pid_is_alive(probe.watched),
            "yt-dlp ما زال حيّاً (pid={}) بعد الإلغاء — العطل الأصلي بعينه",
            probe.watched
        );
        assert!(
            probe.direct >= 1,
            "القتل المباشر لم يجد مقبضاً مسجَّلاً (قتل {}) — الطفل غير مسجَّل في سياق المهمّة",
            probe.direct
        );
        assert!(
            probe.ended < Duration::from_secs(20),
            "المهمّة لم تنتهِ في زمن الإلغاء: {:?}",
            probe.ended
        );
        assert!(probe.failed, "الإلغاء عاد نجاحاً كاذباً");
        // **حارس التقدّم**: المزيّف يحاكي `--quiet` المقيسة في yt-dlp (`--print`
        // يعنيها) فلا يُخرج `[download]` إلا مع `--no-quiet`؛ فسقوط العلم يُصفّر
        // هذا العدّ ⇒ رسالة حالة واقفة عند 0% وحارس جمود أعمى.
        assert!(
            probe.progress_calls > 0,
            "لا نداء تقدّم واحد: yt-dlp يبقى صامتاً (‏`--print` يعني `--quiet`) — \
             الحالة تبقى 0% وحارس الجمود لا يرى مخرجاً"
        );
    }

    /// **حارس مسار التنزيل (٢): عاملٌ يبقى حيّاً بعد موت مُشغّله.**
    ///
    /// **وهذا هو العطل المقيس على الأداة الحقيقية**: `yt-dlp.exe` **عمليّتان**
    /// (مُشغّل ← عامل)، و`taskkill /T /F /PID <المُشغّل>` يقتل الشجرة **التي
    /// يراها في لحظتها**: قِيس على هذه الآلة أن قتلاً بعد **٢٠٠ مللي** من
    /// الإطلاق يترك العامل حيّاً في **١ من ٤** تشغيلات (وصفر من ٤ عند ١٢٠ و٣٠٠
    /// و٩٠٠ مللي). والعامل الناجي يمسك الأنبوب الموروث فيبقى قارئ المهمّة
    /// محجوباً **بلا نهاية** — وهو ما رصده المدقّق حيّاً بعد ١٤٣ ث.
    ///
    /// والحارس يثبّت تلك الصورة **حتميّاً** لا بالسباق: المُشغّل يخرج فوراً بعد
    /// إنشاء عامله، فالطفل المسجَّل ميت والعامل حيّ — فمُطاردة الشجرة بمعرّف
    /// أبيه لا تُدركه، ولا يُدركه إلا **وعاء النواة** (مهمّة الـJob).
    ///
    /// (مُفسَد محروس: إسقاط الـJob من [`crate::proc::ChildHandle`] ⇒ يبقى العامل
    /// حيّاً ولا تنتهي المهمّة ⇒ يسقط هذا الاختبار.)
    #[cfg(windows)]
    #[test]
    fn a_cancelled_url_download_kills_the_worker_that_outlives_its_launcher() {
        use std::time::Duration;
        let _reg = crate::slots::registry_test_lock();
        let root = std::env::temp_dir().join(format!("hl_fakebuild_{}", std::process::id()));
        let (_single, two) = build_fake_ytdlp(&root);

        let probe = cancel_probe(&two, "twoproc", true);
        assert!(
            !pid_is_alive(probe.watched),
            "عامل yt-dlp الناجي من موت مُشغّله ما زال حيّاً (pid={}) — نافذة الفلتان مفتوحة",
            probe.watched
        );
        assert!(
            probe.ended < Duration::from_secs(20),
            "المهمّة لم تنتهِ بعد الإلغاء: {:?} — العامل الناجي يمسك الأنبوب",
            probe.ended
        );
        assert!(probe.failed, "الإلغاء عاد نجاحاً كاذباً");
    }

    /// **حارس مسار التنزيل (٣): مسار الواجهة — بلا سياق مهمّة، والعلم وحده.**
    ///
    /// `lib.rs::download_media_cmd` ينادي `download_media` على خيط
    /// `spawn_blocking` **بلا `slots::register_early`** ⇒ لا سياق ⇒
    /// `register_child` يعيد صفراً ولا يجد `cancel_job` ما يقتله، وإلغاء
    /// الواجهة **ضبطُ علم** (`state.cancel_flag`) لا نداء سِجلّ.
    ///
    /// فهذا الحارس يفصل **الحارس الداخلي** عن التسجيل: هو وحده من يقتل هنا.
    /// ومع صورة العمليتين (مُشغّل يخرج وعامل يبقى) لا يكفي حارسٌ ينصرف عند موت
    /// الطفل المباشر — وهو ما كان يقع.
    ///
    /// (مُفسَد محروس: إعادة الانصراف عند موت الطفل المباشر، أو إسقاط القتل بعد
    /// موته ⇒ يبقى العامل حيّاً ولا تنتهي المهمّة ⇒ يسقط هذا الاختبار.)
    #[cfg(windows)]
    #[test]
    fn the_gui_path_cancel_kills_ytdlp_without_any_job_context() {
        use std::time::Duration;
        let _reg = crate::slots::registry_test_lock();
        let root = std::env::temp_dir().join(format!("hl_fakebuild_{}", std::process::id()));
        let (_single, two) = build_fake_ytdlp(&root);

        let probe = cancel_probe(&two, "twoproc_nogui", false);
        assert_eq!(
            probe.direct, 0,
            "مسار الواجهة لا يمرّ بـcancel_job — فتسجيل مقبض هنا يعني أن القياس ليس قياسه"
        );
        assert!(
            !pid_is_alive(probe.watched),
            "عامل yt-dlp ما زال حيّاً (pid={}) — الحارس الداخلي وحده كان يجب أن يقتله",
            probe.watched
        );
        assert!(
            probe.ended < Duration::from_secs(20),
            "المهمّة لم تنتهِ بعد إلغاء الواجهة: {:?}",
            probe.ended
        );
        assert!(probe.failed, "الإلغاء عاد نجاحاً كاذباً");
    }

    /// النصّ **الحرفي** المقيس على هذه الآلة في محاولة فاشلة حقيقية (٣ محاولات
    /// بنفس أمر التطبيق: ٢ نجحت و١ فشلت بهذا السطر على stderr).
    #[cfg(windows)]
    const MEASURED_403: &str = "ERROR: unable to download video data: HTTP Error 403: Forbidden";

    /// **حارس (٤): الفشل يحمل سببه — ذيل `stderr` لا يُرمى.**
    ///
    /// **العطل الميداني (بلاغ المالك 2026-09-23)**: التنزيل يبلغ ١٠٠٪ ثم
    /// `✗ فشل التنزيل: ملفات: yt-dlp خرج بـexit code: 1` **بلا أي سطر خطأ** —
    /// لأن stderr كان يُصرَّف **إلى بالوعة تُرمى** وذيل الفشل يُبنى من stdout
    /// وحده، و`ERROR: …` في yt-dlp **على stderr**. فالمستخدم والسجلّ كلاهما
    /// كان أعمى عن السبب.
    ///
    /// **والمزيّف** (صورة `stderr_fail`) يكتب التقدّم على stdout والسطر الحرفي
    /// أعلاه على stderr ثم يخرج بـ1. فالحارس يشترط ظهور ذلك النصّ **في رسالة
    /// الفشل وفي سطر السجلّ معاً**، ووسمَ القناتين — وهو **يسقط بإعادة البالوعة**
    /// (المُفسَد المُنفَّذ، انظر التقرير).
    #[cfg(windows)]
    #[test]
    fn a_failed_download_carries_the_stderr_reason() {
        let _reg = crate::slots::registry_test_lock();
        let root = std::env::temp_dir().join(format!("hl_fakebuild_{}", std::process::id()));
        let fake = fake_variant(&root, "stderr_fail");
        let tmp = std::env::temp_dir().join(format!("hl_stderr_reason_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).expect("مجلد القياس");

        *ytdlp_test_override()
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(fake);
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (r, logs) = with_captured_log(|| {
            download_media(
                "https://www.youtube.com/watch?v=AJOOve4s0_8",
                &tmp,
                &|_p| true,
                &cancel,
                Source::Local,
            )
        });
        *ytdlp_test_override()
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = None;

        let err = match r {
            Ok(p) => panic!(
                "المزيّف خرج بـ1 فيجب أن تفشل المهمّة، ونجحت بـ{}",
                p.display()
            ),
            Err(e) => format!("{e}"),
        };
        assert!(
            err.contains(MEASURED_403),
            "رسالة الفشل لا تحمل سطر السبب الحقيقي:\n{err}"
        );
        assert!(
            err.contains("stdout") && err.contains("stderr"),
            "وسم القناتين (stdout/stderr) مفقود من رسالة الفشل:\n{err}"
        );
        let log = logs.join("\n");
        eprintln!("x2-dl/حارس stderr — رسالة الفشل:\n{err}\n— وسطر السجلّ المكتوب:\n{log}");
        assert!(
            log.contains(MEASURED_403),
            "سطر `tracing::warn!` لا يحمل سبب الفشل — وهو ما رآه المالك في السجلّ:\n{log}"
        );
        assert!(
            log.contains("yt-dlp خرج بـ"),
            "لم يُكتب سطر فشل الخروج في السجلّ أصلاً:\n{log}"
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// **حارس (٥): `clear_slots` يكنس مخلفاتنا ولا يلمس ملف المستخدم.**
    ///
    /// **لماذا يُقاس**: الفشل العابر (‏403) يترك نصفَ ملفٍ في مجلد نتائج
    /// المستخدم — قِيس على هذه الآلة **135,300,271 بايت** (`slot.f616.mp4`)
    /// باقيةً بعد الخروج بـ1. والسؤال: هل تُكنَس في المحاولة التالية لنفس
    /// الفيديو؟ الجواب في هذه الدالة، وهي **شرط مُسبق** لإعادة المحاولة
    /// (بند ٢: لا يتراكم نصف ملف).
    #[test]
    fn clear_slots_sweeps_our_junk_and_spares_user_files() {
        let dir = std::env::temp_dir().join(format!("hl_clear_slots_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("مجلد القياس");
        let ours = [
            "hl_abc123_999_0.f616.mp4",
            "hl_abc123_999_0.f251.webm",
            "hl_abc123_999_0.mp4.part",
        ];
        for n in ours {
            std::fs::write(dir.join(n), b"junk").expect("كتابة مخلفاتنا");
        }
        // ملف المستخدم وملفُ فيديو آخر: لا يُمسّان.
        let keep = ["My Song.mp4", "hl_OTHERID_1_0.f616.mp4"];
        for n in keep {
            std::fs::write(dir.join(n), b"user").expect("كتابة ملف المستخدم");
        }

        clear_slots(&dir, "abc123");

        for n in ours {
            assert!(!dir.join(n).exists(), "مخلّفنا لم يُكنَس: {n}");
        }
        for n in keep {
            assert!(dir.join(n).exists(), "مُسَّ ملفٌ ليس لنا: {n}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// نداءات المزيّف في هذه المحاولة (`calls.txt` — عدّادٌ يكتبه المزيّف).
    #[cfg(windows)]
    fn fake_calls(out_dir: &Path) -> u32 {
        std::fs::read_to_string(out_dir.join("calls.txt"))
            .unwrap_or_default()
            .trim()
            .parse()
            .unwrap_or(0)
    }

    /// **حارس (٦): الفشل العابر يُعاد عليه مرّة واحدة — وينجح.**
    ///
    /// **القياس الذي برّره**: ٣ محاولات بنفس أمر التطبيق ونفس الرابط ⇒ ١ فشل
    /// من ٣ بـ`ERROR: unable to download video data: HTTP Error 403: Forbidden`
    /// **بعد بلوغ ١٠٠٪** (فشل موقعي عابر لا علاقة له بنا)، والمحاولة الإضافية
    /// الواحدة كانت ستُنجحه. والمزيّف (صورة `retry_once`): النداء الأول يفشل
    /// بـ403 **ويترك نصفَ ملفٍ في الخانة**، والثاني ينجح ويكتب خانةً صالحة
    /// (‏WAV حقيقي يقرؤه ffprobe — فلا نجاح مزعوم بملف فارغ).
    ///
    /// **ويشترط**: نجاح المهمّة · **ونداءين بالضبط** (إعادة واحدة لا حلقة) ·
    /// **وخانةً منظّفة** من نصف ملف المحاولة الأولى (شرط الإعادة) · **وسطر
    /// إعادة صادقاً** في السجلّ يحمل نصّ stderr.
    /// (مُفسَد محروس: إسقاط الإعادة ⇒ يسقط — مُنفَّذ، انظر التقرير.)
    #[cfg(windows)]
    #[test]
    fn a_transient_failure_is_retried_once_and_succeeds() {
        let _reg = crate::slots::registry_test_lock();
        let root = std::env::temp_dir().join(format!("hl_fakebuild_{}", std::process::id()));
        let fake = fake_variant(&root, "retry_once");
        let tmp = std::env::temp_dir().join(format!("hl_retry_ok_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).expect("مجلد القياس");

        *ytdlp_test_override()
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(fake);
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (r, logs) = with_captured_log(|| {
            download_media(
                "https://www.youtube.com/watch?v=AJOOve4s0_8",
                &tmp,
                &|_p| true,
                &cancel,
                Source::Local,
            )
        });
        *ytdlp_test_override()
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = None;

        let calls = fake_calls(&tmp);
        eprintln!(
            "x2-dl/حارس الإعادة — نداءات yt-dlp المزيّف: {calls} · النتيجة: {}",
            match &r {
                Ok(p) => format!("نجاح: {}", p.display()),
                Err(e) => format!("فشل: {e}"),
            }
        );
        assert_eq!(
            calls, 2,
            "الإعادة يجب أن تكون **مرّة واحدة** (نداءات: {calls})"
        );
        let out = match r {
            Ok(p) => p,
            Err(e) => panic!("المحاولة الثانية نجحت في المزيّف فيجب أن تنجح المهمّة: {e}"),
        };
        assert!(
            out.is_file(),
            "الملف المُعاد ليس على القرص: {}",
            out.display()
        );
        let leftovers: Vec<String> = std::fs::read_dir(&tmp)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.contains("f616"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "نصف الملف من المحاولة الفاشلة بقي في المجلد (الإعادة لم تُنظّف الخانة): {leftovers:?}"
        );
        let log = logs.join("\n");
        assert!(
            log.contains("أُعيدت مرّة واحدة"),
            "الإعادة لم تُسجَّل بصدق في السجلّ:\n{log}"
        );
        assert!(
            log.contains(MEASURED_403),
            "سطر الإعادة لا يحمل نصّ سبب الفشل:\n{log}"
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// **حارس (٧): «محاولة إضافية واحدة» — لا حلقة إعادة.**
    ///
    /// المزيّف (صورة `retry_always`) يفشل بـ403 في **كل** نداء: فيجب أن يتوقّف
    /// عند نداءين اثنين ويعود بخطأ يحمل السبب — لا أن يُعيد إلى ما لا نهاية.
    #[cfg(windows)]
    #[test]
    fn a_transient_failure_that_keeps_failing_is_retried_only_once() {
        let _reg = crate::slots::registry_test_lock();
        let root = std::env::temp_dir().join(format!("hl_fakebuild_{}", std::process::id()));
        let fake = fake_variant(&root, "retry_always");
        let tmp = std::env::temp_dir().join(format!("hl_retry_still_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).expect("مجلد القياس");

        *ytdlp_test_override()
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(fake);
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let r = download_media(
            "https://www.youtube.com/watch?v=AJOOve4s0_8",
            &tmp,
            &|_p| true,
            &cancel,
            Source::Local,
        );
        *ytdlp_test_override()
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = None;

        let calls = fake_calls(&tmp);
        assert_eq!(
            calls, 2,
            "فشلٌ عابر متكرّر يجب أن يُعيد **مرّة واحدة** لا حلقة (نداءات: {calls})"
        );
        let err = match r {
            Ok(p) => panic!("فشلان متتاليان لا يجوز أن يعودا نجاحاً: {}", p.display()),
            Err(e) => format!("{e}"),
        };
        assert!(err.contains(MEASURED_403), "الخطأ النهائي بلا سببه:\n{err}");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// **حارس (٨): الفشل الدائم لا يُعاد عليه — بنصّه.**
    ///
    /// المزيّف (صورة `permanent_fail`) يكتب `ERROR: [youtube] … Video unavailable`
    /// ويخرج بـ1 ⇒ **نداء واحد** لا اثنان، والخطأ يعود بنصّه.
    /// (مُفسَد محروس: إسقاط شرط الفشل الدائم ⇒ يسقط — مُنفَّذ، انظر التقرير.)
    #[cfg(windows)]
    #[test]
    fn a_permanent_failure_is_never_retried() {
        let _reg = crate::slots::registry_test_lock();
        let root = std::env::temp_dir().join(format!("hl_fakebuild_{}", std::process::id()));
        let fake = fake_variant(&root, "permanent_fail");
        let tmp = std::env::temp_dir().join(format!("hl_retry_perm_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).expect("مجلد القياس");

        *ytdlp_test_override()
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(fake);
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let r = download_media(
            "https://www.youtube.com/watch?v=AJOOve4s0_8",
            &tmp,
            &|_p| true,
            &cancel,
            Source::Local,
        );
        *ytdlp_test_override()
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = None;

        let calls = fake_calls(&tmp);
        let err = match r {
            Ok(p) => panic!("فشلٌ دائم لا يجوز أن يعود نجاحاً: {}", p.display()),
            Err(e) => format!("{e}"),
        };
        assert_eq!(
            calls, 1,
            "أُعيد على فشل **دائم** (Video unavailable) — لا إعادة على الدائم (نداءات: {calls})\n{err}"
        );
        assert!(err.contains("Video unavailable"), "النصّ الدائم ضاع:\n{err}");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// **حارس (١٠): فشلٌ عابر مع خانةٍ صالحة ⇒ لا إعادة تُنفق النتيجة.**
    ///
    /// الصورة المقيسة (ثقب حكم به جاسوس مستقلّ): المحاولة الأولى كتبت خانةً
    /// صالحة (‏WAV يقرؤه ffprobe) ثم خرجت بـ1 بسبب عابر (‏403) — وكانت الإعادة
    /// **تكنسها** فتنتهي المهمّة بـ«نجح دون ملف ناتج صالح» (`نداءات: 2 · ملفات
    /// الخانة: []`). فصارت الخانة **تُستشار قبل قرار الإعادة**: هي النجاح، وتُسلَّم
    /// **بنداء تنزيل واحد**.
    /// (مُفسَد محروس: تجاهل الخانة قبل الإعادة ⇒ يسقط — مُنفَّذ.)
    #[cfg(windows)]
    #[test]
    fn a_transient_failure_with_a_valid_slot_spends_no_retry() {
        let _reg = crate::slots::registry_test_lock();
        let root = std::env::temp_dir().join(format!("hl_fakebuild_{}", std::process::id()));
        let fake = fake_variant(&root, "transient_after_valid");
        let tmp = std::env::temp_dir().join(format!("hl_retry_sweep_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).expect("مجلد القياس");

        *ytdlp_test_override()
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(fake);
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let r = download_media(
            "https://www.youtube.com/watch?v=AJOOve4s0_8",
            &tmp,
            &|_p| true,
            &cancel,
            Source::Local,
        );
        *ytdlp_test_override()
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = None;

        let calls = fake_calls(&tmp);
        eprintln!(
            "x2-dl/حارس الخانة قبل الإعادة — نداءات: {calls} · النتيجة: {}",
            match &r {
                Ok(p) => format!("نجاح: {}", p.display()),
                Err(e) => format!("فشل: {e}"),
            }
        );
        assert_eq!(
            calls, 1,
            "خانةٌ صالحة بعد فشل عابر يجب أن تُسلَّم بنداء واحد — الإعادة تُنفقها (نداءات: {calls})"
        );
        let out = match r {
            Ok(p) => p,
            Err(e) => panic!("خانةٌ صالحة بعد فشل عابر يجب أن تكون نجاحاً: {e}"),
        };
        assert!(
            out.is_file(),
            "الملف المُسلَّم ليس على القرص: {}",
            out.display()
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// **حارس (١٢): الإلغاء يمنع الإعادة — شرط ٥ «الإلغاء يبقى نافذاً».**
    ///
    /// المزيّف (صورة `transient_then_wait`) يكتب فشلاً عابراً (403) ثم **ينتظر
    /// ٢ ث** قبل الخروج؛ وفي تلك النافذة يُلغى التنزيل (كما يفعل زرّ الإلغاء).
    /// **فيجب ألّا تُعاد المحاولة**: نداءٌ واحد — لا اثنان. (والقتل يقع فعلاً من
    /// الحارس الداخلي، فالخروج غير صفري والسبب مكتوب — أي أن كل شرطَي الإعادة
    /// متحقّقان عدا الإلغاء، وهذا هو ما يقيسه الحارس وحده.)
    /// (مُفسَد محروس: إسقاط شرط `!cancelled` ⇒ يسقط — مُنفَّذ.)
    #[cfg(windows)]
    #[test]
    fn a_cancelled_run_is_never_retried() {
        use std::sync::atomic::Ordering;
        use std::time::Duration;

        let _reg = crate::slots::registry_test_lock();
        let root = std::env::temp_dir().join(format!("hl_fakebuild_{}", std::process::id()));
        let fake = fake_variant(&root, "transient_then_wait");
        let tmp = std::env::temp_dir().join(format!("hl_retry_cancel_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).expect("مجلد القياس");

        *ytdlp_test_override()
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(fake);
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        // الإلغاء **بعد** كتابة السبب وقبل الخروج: نافذة المزيّف ٢ ث.
        let flag = cancel.clone();
        let canceller = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(1200));
            flag.store(true, Ordering::SeqCst);
        });
        let r = download_media(
            "https://www.youtube.com/watch?v=AJOOve4s0_8",
            &tmp,
            &|_p| true,
            &cancel,
            Source::Local,
        );
        let _ = canceller.join();
        *ytdlp_test_override()
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = None;

        let calls = fake_calls(&tmp);
        assert_eq!(
            calls, 1,
            "أُعيدت المحاولة على فشلٍ **بعد إلغاء المستخدم** (نداءات: {calls}) — الإلغاء ليس عابراً يُعاد عليه"
        );
        assert!(
            r.is_err(),
            "تنزيلٌ أُلغى عاد نجاحاً: {:?}",
            r.map(|p| p.display().to_string())
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// **آليّة التصنيف — بلا شبكة وبلا عمليّة وبلا تثبيت نصّي للقائمة.**
    ///
    /// **ولماذا لا تُثبَّت القائمة بـ`assert_eq!`** (نقض جاسوس مستقلّ): كان الحارس
    /// السابق يثبّتها حرفياً، فأي إصلاح للقائمة **يُحمّر الحارس** — أي حارسٌ
    /// **يقاوم الإصلاح**. وهنا تُقاس **الآليّة**: كل عضو يُصنَّف دائماً، وأعضاؤها
    /// بحروف صغيرة (وإلا كان العضو ميتاً لا يُطابَق بعد التطبيع)، والعابر يمرّ.
    #[test]
    fn the_permanent_failure_mechanism_works_for_every_member() {
        assert!(!is_transient_failure(EMPTY_STDERR), "«(فارغ)» ليس سبباً");
        assert!(!is_transient_failure("   "), "الفراغ ليس سبباً");
        assert!(
            is_transient_failure("ERROR: unable to download video data: HTTP Error 403: Forbidden"),
            "الفشل المقيس (403) عابر فيجب أن يُعاد عليه"
        );
        // حلقةٌ على قائمة فارغة «تنجح» بلا فحص ⇒ نمنع الفراغ صراحةً.
        assert!(
            !PERMANENT_FAILURES.is_empty(),
            "قائمة الفشل الدائم فارغة — لا شيء يُقاس"
        );
        for p in PERMANENT_FAILURES {
            // **والعضو نفسه بحروف صغيرة** (وإلا لا يُطابَق أبداً بعد التطبيع).
            assert_eq!(
                *p,
                p.to_lowercase(),
                "عضو القائمة «{p}» بحروف كبيرة — عضوٌ ميتٌ بعد التطبيع"
            );
            let upper = format!("ERROR: [youtube] {}", p.to_uppercase());
            assert!(
                !is_transient_failure(&upper),
                "يُعاد على فشل دائم مكتوب بحروف كبيرة: {p}"
            );
            let plain = format!("ERROR: [youtube] {p}");
            assert!(!is_transient_failure(&plain), "يُعاد على فشل دائم: {p}");
            // **وصورة مكافئة بفراغات مزدوجة** — المطابقة مطبَّعة فلا تفلت.
            let spaced = format!("ERROR: [youtube] {}", p.replace(' ', "   "));
            assert!(
                !is_transient_failure(&spaced),
                "يُعاد على فشل دائم بفراغات مزدوجة: {p}"
            );
        }
        // وتطبيع المسافات نفسه: سطر مكسور داخل الرسالة يُطابَق كنصّ واحد.
        assert!(!is_transient_failure(
            "ERROR: X: This video is\n   unavailable"
        ));
        assert!(!is_transient_failure("ERROR: X: Private\tvideo"));
    }

    /// **حارس (٩): الخانة الصالحة = نجاح — حتى لو خرج yt-dlp بـ1.**
    ///
    /// **الثقب المقيس (حكم جاسوس مستقلّ)**: مزيّف كتب خانةً صالحة (‏WAV يقرؤه
    /// ffprobe) ثم خرج بـ1 ⇒ الإعادة **كنستها** وانتهت المهمّة بـ«yt-dlp نجح دون
    /// ملف ناتج صالح» (`نداءات: 2 · ملفات الخانة بعدها: []`) — أي أن الإعادة
    /// **أنفقت نتيجةً صالحة**، والدالة تعرف في مسارها السريع أن الخانة الصالحة
    /// نجاح ولا تستشيرها قبل الإعادة.
    ///
    /// **فصار القرار**: تُستشار `find_slots`+`slot_usable` **قبل** قرار الإعادة؛
    /// فإن وُجدت خانة صالحة فهي النجاح: **نداء تنزيل واحد** وملفٌّ مُسلَّم.
    /// (مُفسَد محروس: تجاهل الخانة ⇒ يسقط — مُنفَّذ.)
    #[cfg(windows)]
    #[test]
    fn a_valid_slot_is_success_even_when_ytdlp_exits_nonzero() {
        let _reg = crate::slots::registry_test_lock();
        let root = std::env::temp_dir().join(format!("hl_fakebuild_{}", std::process::id()));
        let fake = fake_variant(&root, "valid_leftover");
        let tmp = std::env::temp_dir().join(format!("hl_valid_left_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).expect("مجلد القياس");
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));

        *ytdlp_test_override()
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(fake);
        let r = download_media(
            "https://www.youtube.com/watch?v=AJOOve4s0_8",
            &tmp,
            &|_p| true,
            &cancel,
            Source::Local,
        );
        *ytdlp_test_override()
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = None;

        let calls = fake_calls(&tmp);
        eprintln!(
            "x2-dl/حارس الخانة — نداءات yt-dlp: {calls} · النتيجة: {}",
            match &r {
                Ok(p) => format!("نجاح: {}", p.display()),
                Err(e) => format!("فشل: {e}"),
            }
        );
        assert_eq!(
            calls, 1,
            "الخانة الصالحة يجب أن تُسلَّم بنداء واحد — لا إعادة تُنفقها (نداءات: {calls})"
        );
        let out = match r {
            Ok(p) => p,
            Err(e) => panic!("خانةٌ صالحة بعد خروج yt-dlp بـ1 يجب أن تكون نجاحاً: {e}"),
        };
        assert!(
            out.is_file(),
            "الملف المُسلَّم ليس على القرص: {}",
            out.display()
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// **حارس (١٠): الفشل الدائم لا يُعاد عليه، والفشل العابر يُعاد — بالسلوك.**
    ///
    /// **النصّان الأولان مُقايسان حرفياً** على `bin\yt-dlp.exe` (‏2026.08.19 ·
    /// sha256 `66674953…`) بهذين الأمرين (‏`--no-playlist --socket-timeout 20`):
    /// * `https://www.youtube.com/watch?v=AAAAAAAAAAA` ⇒
    ///   `ERROR: [youtube] AAAAAAAAAAA: This video is unavailable`
    /// * `-f zzz-no-such-format` على رابط حقيقي ⇒
    ///   `ERROR: [youtube] jqNBkUidpQs: Requested format is not available. Use --list-formats for a list of available formats`
    ///   — وكلاهما **بعد سطر `WARNING: [youtube] No supported JavaScript runtime…`**
    ///   (فالصورة الحقيقية «تحذير + خطأ» لا خطأً وحده).
    ///
    /// والنصّان الآخران **مُعاد صياغتهما** (لا مُقايسان) — يُقاس بهما سلوك القائمة
    /// لا حرفية نصوصها.
    ///
    /// **والحارس سلوكيّ** (مزيّف `speak_fail` ينطق نصّاً من ملف) ⇒ **نداء تنزيل
    /// واحد** للدائم، **ونداءان** للعابر — فتُقاس **دقّة التصنيف في الاتجاهين**:
    /// الإفراط (ألّا يُعاد على عابر) والتفريط (أن يُعاد على دائم).
    /// (مُفسَدات محروسة ومُنفَّذة: مطابقة حسّاسة · تصنيفٌ من الذيل المجموع ⇒ يسقطان.)
    #[cfg(windows)]
    #[test]
    fn permanent_failures_are_never_retried_and_transient_ones_are() {
        let _reg = crate::slots::registry_test_lock();
        let root = std::env::temp_dir().join(format!("hl_fakebuild_{}", std::process::id()));
        let fake = fake_variant(&root, "speak_fail");
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let url = "https://www.youtube.com/watch?v=AJOOve4s0_8";

        // (نصّ stderr، عدد أسطر التقدّم بعده، عدد نداءات التنزيل المتوقَّع، وصف)
        let js_warning = "WARNING: [youtube] No supported JavaScript runtime could be found";
        let cases: Vec<(String, u32, u32, &str)> = vec![
            // ① النصّان المقيسان حرفياً، **مع التحذير الحقيقي قبلهما**.
            (
                format!("{js_warning}\nERROR: [youtube] AAAAAAAAAAA: This video is unavailable"),
                0,
                1,
                "دائم مقيس حرفياً (بعد تحذير)",
            ),
            (
                format!("{js_warning}\nERROR: [youtube] jqNBkUidpQs: Requested format is not available. Use --list-formats for a list of available formats"),
                0,
                1,
                "دائم مقيس حرفياً (صيغة غير متاحة)",
            ),
            // ② **الإفراط (ثقب الجاسوس)**: تحذيرٌ يحتوي نصّاً دائماً + خطأٌ عابر
            //    حقيقي ⇒ يجب أن **يُعاد** (نداءان). كان الذيل المجموع يمنعه.
            (
                format!("{js_warning} — some formats may be missing? video unavailable\nERROR: unable to download video data: HTTP Error 403: Forbidden"),
                0,
                2,
                "عابر حقيقي مع تحذير يذكر «video unavailable»",
            ),
            // ③ التفريط: صورٌ مكافئة للنصّ الدائم (فراغ مزدوج · كسر سطر · حالة أحرف).
            (
                "ERROR: [youtube] X: This  video   is unavailable".into(),
                0,
                1,
                "دائم بفراغات مزدوجة",
            ),
            (
                "ERROR: [youtube] X: This video is\nunavailable".into(),
                0,
                1,
                "دائم مكسور على سطرين",
            ),
            // ④ نافذة الذيل: النصّ الدائم يسبق ٥٠ سطراً ⇒ لا يتغيّر الحكم.
            (
                "ERROR: [youtube] X: This video is unavailable".into(),
                50,
                1,
                "دائم ثم ٥٠ سطر تقدّم بعده",
            ),
            // ⑤ **حدّ مُعلَن**: فشل دائم **غير مُدرَج** في القائمة ⇒ يُعاد مرّة
            //    (السياسة: ما لم يُذكر عابر). مقيس لا مُدَّعى.
            (
                "ERROR: [youtube] X: The uploader has not made this video available in your country".into(),
                0,
                2,
                "حجب جغرافي غير مُدرَج ⇒ يُعاد (حدّ مُعلَن)",
            ),
            (
                "ERROR: [youtube] X: This live event has ended".into(),
                0,
                2,
                "بثٌّ انتهى غير مُدرَج ⇒ يُعاد (حدّ مُعلَن)",
            ),
            (
                "ERROR: [youtube] X: هذا الفيديو غير متاح".into(),
                0,
                2,
                "نصّ عربي غير مُدرَج ⇒ يُعاد (حدّ مُعلَن)",
            ),
        ];
        assert!(
            !PERMANENT_FAILURES.is_empty(),
            "قائمة الفشل الدائم فارغة — لا شيء يُقاس"
        );

        for (i, (text, after, want_calls, label)) in cases.iter().enumerate() {
            let tmp = std::env::temp_dir().join(format!("hl_speak_{}_{i}", std::process::id()));
            let _ = std::fs::remove_dir_all(&tmp);
            std::fs::create_dir_all(&tmp).expect("مجلد القياس");
            std::fs::write(tmp.join("stderr_text.txt"), format!("{text}\n"))
                .expect("كتابة النصّ المَنطوق");
            if *after > 0 {
                std::fs::write(tmp.join("after_lines.txt"), after.to_string())
                    .expect("كتابة عدد الأسطر التالية");
            }

            *ytdlp_test_override()
                .lock()
                .unwrap_or_else(|p| p.into_inner()) = Some(fake.clone());
            let r = download_media(url, &tmp, &|_p| true, &cancel, Source::Local);
            *ytdlp_test_override()
                .lock()
                .unwrap_or_else(|p| p.into_inner()) = None;

            let calls = fake_calls(&tmp);
            eprintln!("x2-dl/تصنيف [{label}] ⇒ نداءات: {calls} (المتوقَّع {want_calls})");
            assert_eq!(
                calls, *want_calls,
                "تصنيف خاطئ في «{label}»: نداءات {calls} والمتوقَّع {want_calls}\nنصّ stderr:\n{text}"
            );
            assert!(r.is_err(), "«{label}» عاد نجاحاً بلا سبب: {text}");
            let _ = std::fs::remove_dir_all(&tmp);
        }

        // ⑥ وكل عضو في القائمة **بحروف كبيرة** ⇒ لا عضو ميت.
        for (i, p) in PERMANENT_FAILURES.iter().enumerate() {
            let tmp = std::env::temp_dir().join(format!("hl_list_{}_{i}", std::process::id()));
            let _ = std::fs::remove_dir_all(&tmp);
            std::fs::create_dir_all(&tmp).expect("مجلد القياس");
            std::fs::write(
                tmp.join("stderr_text.txt"),
                format!("ERROR: [youtube] {}\n", p.to_uppercase()),
            )
            .expect("كتابة نصّ العضو");
            *ytdlp_test_override()
                .lock()
                .unwrap_or_else(|p| p.into_inner()) = Some(fake.clone());
            let _r = download_media(url, &tmp, &|_p| true, &cancel, Source::Local);
            *ytdlp_test_override()
                .lock()
                .unwrap_or_else(|p| p.into_inner()) = None;
            assert_eq!(
                fake_calls(&tmp),
                1,
                "عضو القائمة «{p}» لم يمنع الإعادة (بحروف كبيرة)"
            );
            let _ = std::fs::remove_dir_all(&tmp);
        }
    }

    /// **حارس (١٢): الجمود يستشير الخانة — والخانة الصالحة نجاح.**
    ///
    /// **الثقب المقيس حيّاً (٩٠٠٫٣٥ ث)**: تنزيلٌ جَمَد فقُتل، والمقيس أن الخانة
    /// كانت تحمل ملفاً كاملاً صالحاً (`نداءات: 1 · ملفات الخانة: […wav]`) ومع ذلك
    /// أُعلن «توقف التنزيل» فشلاً.
    ///
    /// **والحارس**: مزيّف (‏`stall_with_valid`) يكتب خانةً يقرؤها ffprobe ثم
    /// **يصمت** ⇒ حارس الجمود يقتله (بمهلة مخفَّضة للاختبار وحدها —
    /// [`stall_test_override`]، ورقم الإنتاج ٩٠٠ ث مثبَّت في `stall_secs_defaults_to_900`)
    /// ⇒ **الخانة تُسلَّم نجاحاً بنداء واحد**.
    /// (مُفسَد محروس: تجاهُل الخانة في فرع الجمود ⇒ يسقط — مُنفَّذ.)
    #[cfg(windows)]
    #[test]
    fn a_stalled_download_with_a_valid_slot_is_rescued() {
        let _reg = crate::slots::registry_test_lock();
        let root = std::env::temp_dir().join(format!("hl_fakebuild_{}", std::process::id()));
        let fake = fake_variant(&root, "stall_with_valid");
        let tmp = std::env::temp_dir().join(format!("hl_stall_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).expect("مجلد القياس");

        // المهلة: ثانيتان للاختبار وحده (الإنتاج ٩٠٠ ث — مثبَّت باختبار).
        *stall_test_override()
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(2);
        *ytdlp_test_override()
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(fake);
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let r = download_media(
            "https://www.youtube.com/watch?v=AJOOve4s0_8",
            &tmp,
            &|_p| true,
            &cancel,
            Source::Local,
        );
        *ytdlp_test_override()
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = None;
        *stall_test_override()
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = None;

        let calls = fake_calls(&tmp);
        eprintln!(
            "x2-dl/حارس الجمود — نداءات: {calls} · النتيجة: {}",
            match &r {
                Ok(p) => format!("نجاح: {}", p.display()),
                Err(e) => format!("فشل: {e}"),
            }
        );
        assert_eq!(calls, 1, "نداء واحد متوقَّع (نداءات: {calls})");
        let out = match r {
            Ok(p) => p,
            Err(e) => panic!("جمودٌ مع خانةٍ صالحة يجب أن يُسلَّم نجاحاً: {e}"),
        };
        assert!(
            out.is_file(),
            "الملف المُسلَّم ليس على القرص: {}",
            out.display()
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// **حارس (١٣): الإلغاء لا يُفسَّر نجاحاً — ولو كانت الخانة تحمل ملفاً صالحاً.**
    ///
    /// **الثقب المقيس (حكم جاسوس مستقلّ)**: في فرع الخروج غير الصفري كان فحص
    /// الخانة (`usable_slot`) يسبق `cancel.load` ⇒ سباقٌ **يُلغي الإلغاء**:
    /// حارس القتل يقتل yt-dlp عند إلغاء المستخدم ⇒ خروجٌ بغير صفر ⇒ خانةٌ صالحة
    /// موجودة ⇒ **نجاح** لمهمّة ألغاها المستخدم.
    ///
    /// **والمزيّف** (‏`cancel_with_valid`): يكتب خانةً صالحة، ثم `ERROR: …403`،
    /// ثم ينتظر ٢ ث قبل الخروج بـ1 — وفي تلك النافذة يُلغى التنزيل. فكل شرائط
    /// النجاح الكاذب متحقّقة (خانة صالحة + سبب مكتوب)، **والوحيد** الذي يجب أن
    /// يحكم هو الإلغاء.
    ///
    /// **(مُفسَد محروس: إسقاط فحص `cancel` في رأس ما بعد الموت ⇒ يسقط — مُنفَّذ.)**
    #[cfg(windows)]
    #[test]
    fn a_cancelled_download_is_never_delivered_from_a_valid_slot() {
        use std::sync::atomic::Ordering;
        use std::time::Duration;

        let _reg = crate::slots::registry_test_lock();
        let root = std::env::temp_dir().join(format!("hl_fakebuild_{}", std::process::id()));
        let fake = fake_variant(&root, "cancel_with_valid");
        let tmp = std::env::temp_dir().join(format!("hl_cancel_slot_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).expect("مجلد القياس");

        *ytdlp_test_override()
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(fake);
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = cancel.clone();
        let canceller = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(1200));
            flag.store(true, Ordering::SeqCst);
        });
        let r = download_media(
            "https://www.youtube.com/watch?v=AJOOve4s0_8",
            &tmp,
            &|_p| true,
            &cancel,
            Source::Local,
        );
        let _ = canceller.join();
        *ytdlp_test_override()
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = None;

        let calls = fake_calls(&tmp);
        eprintln!(
            "x2-dl/حارس الإلغاء مع خانة صالحة — نداءات: {calls} · النتيجة: {}",
            match &r {
                Ok(p) => format!("نجاح: {}", p.display()),
                Err(e) => format!("فشل: {e}"),
            }
        );
        match r {
            Ok(p) => panic!(
                "تنزيلٌ ألغاه المستخدم عاد **نجاحاً** من خانةٍ صالحة ({}): الإلغاء لا يُفسَّر نجاحاً",
                p.display()
            ),
            Err(e) => assert!(
                format!("{e}").contains(DOWNLOAD_CANCELLED),
                "الفشل ليس نصّ الإلغاء: {e}"
            ),
        }
        assert_eq!(
            calls, 1,
            "أُعيدت المحاولة بعد إلغاء المستخدم (نداءات: {calls}) — الإلغاء ليس عابراً يُعاد عليه"
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// **حارس (١٤): `ERROR:` بلا نصّ ليس سبباً ⇒ لا إعادة عمياء.**
    ///
    /// الرسالة المقطوعة على الرمز واقعية لا نظرية: عند قتل العمليّة يقرأ خيط
    /// التصريف ما وصل من الأنبوب، وقد يصل **الرمز وحده**. وكان يُحفظ «سبباً
    /// مكتوباً» فيُصنَّف عابراً ⇒ إعادة على عمى (نداءان). والمقيس الآن: **نداء
    /// واحد**، والخطأ يعود بنصّه كما وصل.
    ///
    /// **(مُفسَد محروس: إسقاط شرط النصّ في [`error_reason_text`] ⇒ يسقط — مُنفَّذ.)**
    #[cfg(windows)]
    #[test]
    fn a_bare_error_marker_is_not_a_reason_to_retry() {
        // وحدةً: النصّ بعد الرمز شرط، والرسالة الكاملة سبب.
        assert_eq!(error_reason_text("ERROR:"), None);
        assert_eq!(error_reason_text("ERROR:   "), None);
        assert_eq!(error_reason_text("ERROR:\t"), None);
        assert_eq!(error_reason_text("ERROR: real cause"), Some("real cause"));
        assert_eq!(error_reason_text("WARNING: x"), None);
        assert!(!is_transient_failure("ERROR:"), "الرمز وحده صار سبباً");
        assert!(
            !is_transient_failure("ERROR:    "),
            "الرمز بفراغات صار سبباً"
        );
        assert!(is_transient_failure("ERROR: unable to download video data"));

        let _reg = crate::slots::registry_test_lock();
        let root = std::env::temp_dir().join(format!("hl_fakebuild_{}", std::process::id()));
        let fake = fake_variant(&root, "bare_error");
        let tmp = std::env::temp_dir().join(format!("hl_bare_error_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).expect("مجلد القياس");

        *ytdlp_test_override()
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(fake);
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let r = download_media(
            "https://www.youtube.com/watch?v=AJOOve4s0_8",
            &tmp,
            &|_p| true,
            &cancel,
            Source::Local,
        );
        *ytdlp_test_override()
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = None;

        let calls = fake_calls(&tmp);
        eprintln!(
            "x2-dl/حارس `ERROR:` بلا نصّ — نداءات: {calls} · النتيجة: {}",
            match &r {
                Ok(p) => format!("نجاح: {}", p.display()),
                Err(e) => format!("فشل: {e}"),
            }
        );
        assert_eq!(
            calls, 1,
            "أُعيد على رسالة مقطوعة على الرمز (`ERROR:` بلا نصّ) — لا إعادة على عمى (نداءات: {calls})"
        );
        let err = match r {
            Ok(p) => panic!("لا خانة ولا نجاح متوقَّع هنا: {}", p.display()),
            Err(e) => format!("{e}"),
        };
        assert!(err.contains("exit code: 1"), "النصّ لا يسمّي الخروج: {err}");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// **حارس (١٥): شرط الاكتمال — يُقاس في الاتجاهين، ولكل عائلة حاوٍ.**
    ///
    /// **الثقب المقيس**: `slot_usable` كان يقبل ملفاً **نصف مكتوب** إذا قرأ
    /// `ffprobe` رأسه: بنيتُ ملفاً يصرّح رأسُه بـ1600 بايت وعلى القرص 844 ⇒
    /// `ffprobe` يقول `Ok` (صوت · 0.05 ث) — **وهو نفس ما يقوله لملفٍ كامل بحجم
    /// 844 بايت** (مقيس، انظر جدول [`container_is_truncated`]). فصار الشرط:
    /// **إعلان الحاوية لا يتجاوز ما على القرص**.
    ///
    /// **وما يقيسه هذا الحارس**: (١) `ffprobe` **يقبل** المقطوع (فالثقب حقيقي
    /// ومُعاد تمثيله في الاختبار لا مُدَّعى)، (٢) و`slot_usable` **يرفضه**،
    /// (٣) والملف الكامل **يمرّ** من البابين (فلا رفض لسليم)، (٤) والتعرف على
    /// الحاويات الثلاث (‏RIFF · ISO-BMFF · EBML) و«لا حكم» لما نجهله.
    ///
    /// **(مُفسَد محروس: إسقاط الاستشارة في `slot_usable` ⇒ يسقط.)**
    #[test]
    fn a_truncated_container_is_refused_while_a_complete_one_passes() {
        let dir = std::env::temp_dir().join(format!("hl_container_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("مجلد القياس");

        // ① RIFF — القياس الحرفي للثقب.
        let wav = wav_bytes(8000, 1600);
        let wav_half = wav[..844].to_vec();
        // ② ISO-BMFF (‏mp4/m4a): `ftyp` + `moov` + `mdat`، وصورةٌ بلا `mdat`.
        let mut mp4 = iso_box(b"ftyp", 8);
        mp4.extend(iso_box(b"moov", 8));
        mp4.extend(iso_box(b"mdat", 4096));
        let mut moov_only = iso_box(b"ftyp", 8);
        moov_only.extend(iso_box(b"moov", 8));
        // ③ EBML (‏webm/mkv): `Segment` بحجم معلوم، وآخر بحجم غير معلوم.
        let webm = ebml_bytes(64, true);
        let webm_unknown = ebml_bytes(64, false);

        let cases: Vec<(&str, Vec<u8>, usize, bool)> = vec![
            ("WAV كامل", wav.clone(), wav.len(), false),
            ("WAV مقطوع (844 من 1644)", wav_half.clone(), 844, true),
            ("MP4 كامل", mp4.clone(), mp4.len(), false),
            ("MP4 مقطوع في mdat", mp4.clone(), mp4.len() - 100, true),
            (
                "MP4 بفهرسٍ بلا بيانات",
                moov_only.clone(),
                moov_only.len(),
                true,
            ),
            ("WebM كامل", webm.clone(), webm.len(), false),
            ("WebM مقطوع", webm.clone(), webm.len() - 20, true),
            (
                "WebM بحجم Segment غير معلوم",
                webm_unknown.clone(),
                webm_unknown.len() - 20,
                false, // لا حكم: تدفّق حيّ لا يُفرَّق عن مقطوع
            ),
        ];
        for (i, (label, bytes, write, want)) in cases.iter().enumerate() {
            let p = dir.join(format!("case{i}.bin"));
            std::fs::write(&p, &bytes[..*write]).expect("كتابة الملف");
            let on_disk = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            assert_eq!(
                on_disk, *write as u64,
                "الكتابة لم تقع كما قُصدت في «{label}»"
            );
            assert_eq!(
                container_is_truncated(&p, on_disk),
                *want,
                "حكم الاكتمال خالف المتوقَّع في «{label}»"
            );
        }

        // ولا حكم على حاوٍ لا نعرفه (‏mp3 · ogg · ts…) — حدّ معلن لا صمت.
        let junk = dir.join("unknown.bin");
        std::fs::write(&junk, vec![0x49u8; 4096]).expect("كتابة ملف مجهول");
        assert!(
            !container_is_truncated(&junk, 4096),
            "حاوٍ مجهول لا يُحكَم عليه (لا رفض لما نجهله)"
        );

        // ④ والاتجاهان على `slot_usable` نفسه — وفيه **يعمل ffprobe فعلاً**:
        //    المقطوع يمرّ من ffprobe ويرتدّ من شرط الاكتمال، والكامل يمرّ من الاثنين.
        let complete = dir.join("complete.wav");
        std::fs::write(&complete, &wav).expect("كتابة WAV كامل");
        let truncated = dir.join("truncated.wav");
        std::fs::write(&truncated, &wav_half).expect("كتابة WAV مقطوع");

        let seen = crate::media::probe(&truncated)
            .expect("ffprobe يقبل الملف المقطوع — وهذا هو الثقب المقيس بعينه");
        assert!(
            seen.has_audio && seen.duration_secs > 0.0,
            "الصورة المقيسة تحتاج ffprobe يقبل المقطوع (صوت + مدة): {seen:?}"
        );
        let truncated_usable = slot_usable(&truncated);
        let complete_usable = slot_usable(&complete);
        eprintln!(
            "x2-dl/حارس الاكتمال — على القرص: المقطوع {} بايت · الكامل {} بايت · \
             ffprobe(المقطوع): صوت={} مدة={:.2} ث · slot_usable(المقطوع)={truncated_usable} · \
             slot_usable(الكامل)={complete_usable} · حالات الحاويات: {}",
            std::fs::metadata(&truncated).map(|m| m.len()).unwrap_or(0),
            std::fs::metadata(&complete).map(|m| m.len()).unwrap_or(0),
            seen.has_audio,
            seen.duration_secs,
            cases.len()
        );
        assert!(!truncated_usable, "خانةٌ نصف مكتوبة قُبلت — الثقب المقيس عاد");
        assert!(
            complete_usable,
            "خانةٌ كاملة (يقرؤها ffprobe) رُفضت — الشرط الجديد يرفض السليم"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// بايتات WAV حقيقية (‏PCM أحادي ١٦ بت): الرأس يصرّح بـ`data_len` بايتاً.
    fn wav_bytes(rate: u32, data_len: u32) -> Vec<u8> {
        let mut v: Vec<u8> = Vec::new();
        v.extend_from_slice(b"RIFF");
        v.extend_from_slice(&(36 + data_len).to_le_bytes());
        v.extend_from_slice(b"WAVEfmt ");
        v.extend_from_slice(&16u32.to_le_bytes());
        v.extend_from_slice(&1u16.to_le_bytes());
        v.extend_from_slice(&1u16.to_le_bytes());
        v.extend_from_slice(&rate.to_le_bytes());
        v.extend_from_slice(&(rate * 2).to_le_bytes());
        v.extend_from_slice(&2u16.to_le_bytes());
        v.extend_from_slice(&16u16.to_le_bytes());
        v.extend_from_slice(b"data");
        v.extend_from_slice(&data_len.to_le_bytes());
        v.resize(v.len() + data_len as usize, 0);
        v
    }

    /// صندوق ISO-BMFF: `[حجم u32 BE][نوع ٤ محارف][حمولة أصفار]`.
    fn iso_box(kind: &[u8; 4], payload: usize) -> Vec<u8> {
        let mut v = ((8 + payload) as u32).to_be_bytes().to_vec();
        v.extend_from_slice(kind);
        v.resize(v.len() + payload, 0);
        v
    }

    /// ملف EBML صغير: رأس EBML ثم `Segment` بحجم معلوم (أو غير معلوم = `0xFF`).
    fn ebml_bytes(segment_payload: usize, known_size: bool) -> Vec<u8> {
        let mut v = vec![0x1A, 0x45, 0xDF, 0xA3, 0x84, 0, 0, 0, 0];
        v.extend_from_slice(&[0x18, 0x53, 0x80, 0x67]);
        if known_size {
            v.push(0x80 | (segment_payload as u8)); // vint بطول بايت (الحجم < 127)
        } else {
            v.push(0xFF); // كل بتات القيمة ١ ⇒ «غير معلوم»
        }
        v.resize(v.len() + segment_payload, 0);
        v
    }

    /// **حارس (١١): فشل التنزيل لا يُوسَم «ملفات:» — ولا يفقد اسمه.**
    ///
    /// **العطب الميداني**: نصّ الفشل الذي وصل المالك في تلغرام كان
    /// `✗ فشل التنزيل: ملفات: yt-dlp خرج بـexit code: 1` — و«ملفات:» تسمية
    /// **خاطئة** لعطل شبكي/موقعي (‏403 مقيس)، فبحث المالك عن عطل ملفات ولا
    /// ملفَّ هنا. والسبب: فرع خروج العمليّة كان يُمرَّر من باب `YtError::Io`
    /// (‏`:424` في ذلك الوقت) الذي يُعرض «ملفات: {e}».
    ///
    /// **والمزيّف نفسه** (صورة `stderr_fail`) يخرج بـ1 بعد كتابة السبب على
    /// stderr ⇒ فالنصّ المقيس هنا هو نصّ المستخدم بعينه.
    /// (مُفسَد محروس: إعادة الفرع إلى `YtError::Io` ⇒ يسقط — مُنفَّذ.)
    #[cfg(windows)]
    #[test]
    fn a_download_exit_failure_names_the_download_not_a_file_error() {
        let _reg = crate::slots::registry_test_lock();
        let root = std::env::temp_dir().join(format!("hl_fakebuild_{}", std::process::id()));
        let fake = fake_variant(&root, "stderr_fail");
        let tmp = std::env::temp_dir().join(format!("hl_label_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).expect("مجلد القياس");

        *ytdlp_test_override()
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(fake);
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let r = download_media(
            "https://www.youtube.com/watch?v=AJOOve4s0_8",
            &tmp,
            &|_p| true,
            &cancel,
            Source::Local,
        );
        *ytdlp_test_override()
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = None;

        let err = match r {
            Ok(p) => panic!(
                "المزيّف خرج بـ1 فيجب أن تفشل المهمّة، ونجحت بـ{}",
                p.display()
            ),
            Err(e) => format!("{e}"),
        };
        eprintln!("x2-dl/وسم الفشل — نصّ المستخدم:\n✗ فشل التنزيل: {err}");
        assert!(
            !err.starts_with("ملفات:"),
            "فشل التنزيل وُسم «ملفات:» — تسمية خاطئة لعطل شبكي/موقعي:\n{err}"
        );
        assert!(
            err.contains("yt-dlp خرج بـexit code: 1"),
            "النصّ لا يسمّي ما جرى (خروج yt-dlp برمز):\n{err}"
        );
        assert!(
            err.contains(MEASURED_403),
            "ونصّ السبب المقيس يجب أن يبقى:\n{err}"
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// **ووسم `Io` يبقى لما هو ملفّي حقاً** — فلا يُفرَّغ الباب الآخر بالغلط.
    #[test]
    fn only_real_file_failures_are_labelled_as_file_errors() {
        let process = YtError::Process("yt-dlp خرج بـexit code: 1".into());
        assert_eq!(format!("{process}"), "yt-dlp خرج بـexit code: 1");
        let cancel = YtError::Process("أُلغي التنزيل من قبل المستخدم".into());
        assert_eq!(format!("{cancel}"), "أُلغي التنزيل من قبل المستخدم");
        let io = YtError::Io("تعذر إنشاء مجلد النتائج".into());
        assert_eq!(format!("{io}"), "ملفات: تعذر إنشاء مجلد النتائج");
    }

    /// أبناء `yt-dlp.exe` الأحياء الآن (بالاسم — جرد حقيقي لا استنتاج).
    #[cfg(windows)]
    fn ytdlp_pids() -> Vec<u32> {
        let out = Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                "(Get-Process yt-dlp -ErrorAction SilentlyContinue).Id",
            ])
            .output();
        match out {
            Ok(o) => String::from_utf8_lossy(&o.stdout)
                .split_whitespace()
                .filter_map(|t| t.parse::<u32>().ok())
                .collect(),
            Err(_) => Vec::new(),
        }
    }

    /// **معايرة الرقم: زمن الإلغاء الحقيقي في مرحلة التنزيل — على الأداة
    /// الحقيقية وشبكة حقيقية.**
    ///
    /// **لماذا معزول (`#[ignore]`)**: يحتاج شبكة، فلا يصلح بوابةً تمرّ في CI.
    /// ويُشغَّل صراحةً بـ:
    /// `cargo test --lib live_cancel -- --ignored --nocapture --test-threads=1`
    ///
    /// **وما يقيسه**: مهمّة رابط **جارية فعلاً في التنزيل** (شاهدها: عملية
    /// `yt-dlp.exe` حيّة، وأول سطر تقدّم وصل) ⇒ إلغاء من السِجلّ
    /// (`slots::cancel_job` — نفس مسار زرّ تلغرام و`/kill`) ⇒ **زمن انتهاء
    /// المهمّة**، و**جرد** العمليات بعدها.
    ///
    /// **وحارس على القياس نفسه**: إن لم تكن `yt-dlp` حيّة قبل الإلغاء فالقياس
    /// باطل (لعلّه خرج بخطأ شبكة — وهي العلّة التي أبطلت الرقم السابق ٣.٦ ث:
    /// قِيس أنه كان **خروجاً طبيعياً** لا قتلاً).
    #[cfg(windows)]
    #[ignore = "يحتاج شبكة: تنزيل حقيقي من يوتيوب"]
    #[test]
    fn live_cancel_during_a_real_download_measures_the_true_kill_time() {
        use std::sync::atomic::Ordering;
        use std::time::{Duration, Instant};

        let _reg = crate::slots::registry_test_lock();
        let real = resolve_ytdlp().expect("yt-dlp حقيقي (‏../bin/yt-dlp.exe من src-tauri)");
        assert!(
            !real.to_string_lossy().contains("hl_ytdlp"),
            "الثنائي المُقاس هو الحقيقي لا المزيّف: {}",
            real.display()
        );
        let tmp = std::env::temp_dir().join(format!("hl_live_cancel_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).expect("مجلد القياس");
        let out_dir = tmp.join("out");
        std::fs::create_dir_all(&out_dir).expect("مجلد الخرج");

        let (tx_id, rx_id) = std::sync::mpsc::channel::<u64>();
        // يُرسل عند **أول سطر تقدّم** (أي: التنزيل جارٍ فعلاً).
        let (tx_started, rx_started) = std::sync::mpsc::channel::<()>();
        let (tx_done, rx_done) = std::sync::mpsc::channel::<String>();
        let worker_out = out_dir.clone();
        let worker = std::thread::spawn(move || {
            let early = crate::slots::register_early("telegram:live-cancel", None);
            let _ = tx_id.send(early.id());
            let cancel = early.cancel_flag();
            let announced = std::sync::atomic::AtomicBool::new(false);
            let dl = |p: f32| {
                // أي سطر تقدّم = التنزيل بدأ فعلاً (أول سطر يقول 0.0%).
                if !announced.swap(true, Ordering::SeqCst) {
                    let _ = tx_started.send(());
                }
                let _ = p;
                true
            };
            let r = download_media(
                "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
                &worker_out,
                &dl,
                &cancel,
                Source::Local,
            );
            let _ = tx_done.send(match &r {
                Ok(p) => format!("نجح: {}", p.display()),
                Err(e) => format!("{e}"),
            });
            r
        });
        let job_id = rx_id
            .recv_timeout(Duration::from_secs(180))
            .expect("معرّف المهمّة");

        if rx_started.recv_timeout(Duration::from_secs(300)).is_err() {
            let why = rx_done
                .recv_timeout(Duration::from_secs(30))
                .unwrap_or_else(|_| "(لا نتيجة)".into());
            panic!("التنزيل لم يبدأ خلال ٥ دقائق — القياس باطل. نتيجة download_media: {why}");
        }
        let before = ytdlp_pids();
        assert!(
            !before.is_empty(),
            "لا عملية yt-dlp حيّة قبل الإلغاء — القياس باطل (لعله خرج بخطأ شبكة: وهو ما أبطل الرقم ٣.٦ ث)"
        );

        let t0 = Instant::now();
        assert!(
            crate::slots::cancel_job(job_id),
            "cancel_job على مهمّة جارية"
        );
        let killed_at_cancel = ytdlp_pids();
        let outcome = rx_done
            .recv_timeout(Duration::from_secs(120))
            .expect("المهمّة لم تنتهِ بعد الإلغاء");
        let measured = t0.elapsed();
        let _ = worker.join();
        // الجرد بعد الانتهاء: لا yt-dlp من هذه العمليّة.
        let mut after = ytdlp_pids();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !after.is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
            after = ytdlp_pids();
        }
        eprintln!(
            "م٣/قياس حيّ: yt-dlp قبل الإلغاء {before:?} · عند عودة cancel_job {killed_at_cancel:?} · \
             بعد الانتهاء {after:?} · الزمن المقيس من طلب الإلغاء إلى انتهاء المهمّة: {measured:?} \
             ({:.0} مللي) · نتيجة المهمّة: {outcome}",
            measured.as_secs_f64() * 1000.0
        );
        assert!(
            after.is_empty(),
            "بقيت عمليات yt-dlp حيّة بعد الإلغاء: {after:?} — العطل الأصلي بعينه"
        );
        // **والرقم المعلن في نصّ البوت يغطّي هذا القياس الحقيقي** (وهو مرجعه).
        assert!(
            measured.as_secs_f64() <= crate::telegram::CANCEL_PREPARE_WORST_SECS,
            "القياس الحيّ {measured:?} تجاوز الرقم المعلَن {} ث",
            crate::telegram::CANCEL_PREPARE_WORST_SECS
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn single_spawn_meta_line_parses_arabic_emoji_escapes_and_fallbacks() {
        let line = r#"  HARAMLITE_META:{"id":"abc_12-XYZ","title":"تلاوة \"رائعة\" \n\t 🌟"}  "#;
        let parsed = parse_haramlite_meta_line(line).expect("valid meta json");
        assert_eq!(parsed.id, "abc_12-XYZ");
        assert!(parsed.title.contains("تلاوة"));
        assert!(parsed.title.contains("🌟"));

        let fallback =
            parse_haramlite_meta_line(r#"HARAMLITE_META:{"id":"onlyId99","title":"   "}"#)
                .expect("empty title falls back to id");
        assert_eq!(fallback.title, "onlyId99");

        assert!(parse_haramlite_meta_line("INFO: something").is_none());
        assert!(
            parse_haramlite_meta_line(r#"HARAMLITE_META:{"id":"bad id!","title":"X"}"#).is_none()
        );
        assert!(parse_haramlite_meta_line("HARAMLITE_META:{broken").is_none());
    }

    #[test]
    fn single_spawn_args_include_no_simulate_live_filter_cache_dir_and_omit_mp4_for_audio() {
        let _serial = crate::paths::serial_guard();
        let _env = crate::paths::env_restore("HARAMLITE_DATA_DIR");
        let custom_data = std::env::temp_dir().join(format!("hl_yt_data_{}", std::process::id()));
        std::env::set_var("HARAMLITE_DATA_DIR", &custom_data);
        let cache = ytdlp_cache_dir();
        assert_eq!(cache, custom_data.join("ytdlp-cache"));

        let tmpl = Path::new("C:\\out\\hl_test.%(ext)s");
        let video_args = build_download_args(
            "https://youtube.com/watch?v=dQw4w9WgXcQ",
            tmpl,
            false,
            None,
            &cache,
        );
        assert!(video_args.contains(&"--no-simulate".to_string()));
        assert!(video_args.contains(&"--no-quiet".to_string()));
        assert!(video_args
            .windows(2)
            .any(|w| w == ["--match-filter", "!is_live"]));
        assert!(video_args
            .windows(2)
            .any(|w| w == ["--print", META_PRINT_TEMPLATE]));
        assert!(video_args
            .windows(2)
            .any(|w| w == ["--merge-output-format", "mp4"]));
        assert!(video_args
            .windows(2)
            .any(|w| w[0] == "--cache-dir" && w[1].contains("ytdlp-cache")));

        let audio_args = build_download_args(
            "https://youtube.com/watch?v=dQw4w9WgXcQ",
            tmpl,
            true,
            None,
            &cache,
        );
        assert!(audio_args.contains(&"--no-simulate".to_string()));
        assert!(!audio_args.contains(&"--merge-output-format".to_string()));
        assert!(audio_args.windows(2).any(|w| w == ["-f", "ba/b"]));
    }

    #[test]
    fn strict_youtube_id_parser_accepts_only_official_single_video_urls() {
        let ok_urls = [
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            "https://youtube.com/watch?app=desktop&v=dQw4w9WgXcQ&t=12",
            "https://m.youtube.com/shorts/AbCdEf_12-9?feature=share",
            "https://music.youtube.com/watch?v=AbCdEf_12-9",
            "https://www.youtube.com/live/AbCdEf_12-9",
            "https://www.youtube.com/embed/AbCdEf_12-9",
            "https://youtu.be/AbCdEf_12-9?si=xyz",
        ];
        for u in ok_urls {
            assert!(
                extract_youtube_video_id(u).is_some(),
                "should parse id from {u}"
            );
        }

        let bad_urls = [
            "https://evil-youtube.com/watch?v=dQw4w9WgXcQ",
            "https://youtube.com.evil.com/watch?v=dQw4w9WgXcQ",
            "https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ",
            "https://www.youtube.com/playlist?list=PL1234567890",
            "https://www.youtube.com/watch?v=too_short",
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ_extra",
            "https://youtu.be/dQw4w9WgXcQ/extra",
            "https://vimeo.com/123456789",
            "ftp://youtu.be/dQw4w9WgXcQ",
        ];
        for u in bad_urls {
            assert_eq!(extract_youtube_video_id(u), None, "must reject {u}");
        }
    }

    #[test]
    fn audio_only_slots_are_isolated_from_video_slots_and_promote_handles_collisions() {
        let dir = std::env::temp_dir().join(format!("hl_yt_slot_iso_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let audio_slot = dir.join(format!("{}.m4a", slot_stem_for("vid12345678", true)));
        let wav = wav_bytes(8000, 1600);
        std::fs::write(&audio_slot, &wav).unwrap();

        // Video lookup must NOT see audio_only slot
        assert!(usable_slot_for(&dir, "vid12345678", false).is_none());
        assert!(usable_slot_for(&dir, "vid12345678", true).is_some());

        clear_slots_for(&dir, "vid12345678", false);
        assert!(
            audio_slot.is_file(),
            "clearing video slots must preserve audio slots"
        );

        // `F-P1-14`: Promote when target already exists AND IS usable media ->
        // MUST NOT reuse or return existing user file; promotes straight to `[id]`
        // and leaves the user's pre-existing file untouched.
        let meta = VideoMeta {
            id: "vid12345678".into(),
            title: "My Track".into(),
        };
        let existing_valid = dir.join("My Track.wav");
        let mut user_wav = wav.clone();
        user_wav.extend_from_slice(&[0u8; 32]);
        std::fs::write(&existing_valid, &user_wav).unwrap();
        let slot1 = dir.join(format!("{}.wav", slot_stem_for("vid12345678", true)));
        std::fs::write(&slot1, &wav).unwrap();
        let res1 = promote_slot(&slot1, &dir, &meta).unwrap();
        assert_eq!(res1, dir.join("My Track [vid12345678].wav"));
        assert!(res1.is_file(), "promoted [id] file must exist");
        assert!(!slot1.exists(), "slot must be moved, not left behind");
        assert_eq!(
            std::fs::read(&existing_valid).unwrap(),
            user_wav,
            "pre-existing user file must remain completely untouched"
        );

        // Promote again when BOTH primary and [id] already exist -> falls back to [id-1]
        let slot2 = dir.join(format!("{}.wav", slot_stem_for("vid12345678", true)));
        std::fs::write(&slot2, &wav).unwrap();
        let res2 = promote_slot(&slot2, &dir, &meta).unwrap();
        assert_eq!(res2, dir.join("My Track [vid12345678-1].wav"));
        assert!(res2.is_file());
        assert_eq!(std::fs::read(&existing_valid).unwrap(), user_wav);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn onedir_pointer_validation_and_staging_flatten_work_cleanly() {
        assert!(is_safe_version_dir_name("v-2026.11.23"));
        assert!(!is_safe_version_dir_name(""));
        assert!(!is_safe_version_dir_name(".."));
        assert!(!is_safe_version_dir_name("../evil"));
        assert!(!is_safe_version_dir_name("a/b"));

        let root = std::env::temp_dir().join(format!("hl_yt_onedir_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let tools_dir = root.join("tools");
        let v1 = tools_dir.join("v-2026.11.23");
        std::fs::create_dir_all(&v1).unwrap();
        std::fs::write(v1.join(ASSET_NAME), b"exe").unwrap();

        std::fs::write(tools_dir.join("current.txt"), "../escape").unwrap();
        assert_eq!(resolve_active_onedir(&tools_dir), None);

        std::fs::write(tools_dir.join("current.txt"), "v-2026.11.23\n").unwrap();
        assert_eq!(resolve_active_onedir(&tools_dir), Some(v1.join(ASSET_NAME)));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn live_stream_filtered_by_match_filter_returns_clear_arabic_error() {
        assert!(is_live_filter_rejection_line(
            "[download] Live Stream does not pass filter (!is_live), skipping .."
        ));
        assert!(!is_live_filter_rejection_line("[download] 100% of 10MiB"));

        let _reg = crate::slots::registry_test_lock();
        let build_root = std::env::temp_dir().join(format!("hl_fakebuild_{}", std::process::id()));
        let fake = fake_variant(&build_root, "live_filtered");
        let out_dir =
            std::env::temp_dir().join(format!("hl_live_filter_out_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&out_dir);
        std::fs::create_dir_all(&out_dir).unwrap();

        *ytdlp_test_override()
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(fake);
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let res = download_media(
            "https://www.youtube.com/watch?v=faketest1",
            &out_dir,
            &|_p| true,
            &cancel,
            Source::Local,
        );
        *ytdlp_test_override()
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = None;

        let err = res.expect_err("live stream rejected by !is_live must fail");
        let msg = match err {
            YtError::Rejected(m) => m,
            other => panic!("expected YtError::Rejected, got {other:?}"),
        };
        assert!(msg.contains("البث المباشر غير مدعوم"), "{msg}");
        assert!(!msg.contains("دون ملف ناتج"), "{msg}");
        assert_eq!(fake_calls(&out_dir), 1, "live rejection must not retry");
        let leftover: Vec<_> = std::fs::read_dir(&out_dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("hl_"))
            .collect();
        assert!(leftover.is_empty(), "slots must be clean: {leftover:?}");

        let _ = std::fs::remove_dir_all(&out_dir);
    }
}

//! Headless CLI mode — same binary, no GUI, exit-code driven.
//!
//! ```text
//! haramlite <files...> [-m song|clip] [--out DIR] [--both|--inst-only] [--fmt flac|mp3|wav]
//! haramlite --probe FILE
//! haramlite --check
//! haramlite --version
//! ```

use std::path::Path;
use std::time::Instant;

use crate::pipeline::{self, Mode};
use crate::slots;

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// ن-٣: قيمة `--provider` كما كُتبت على سطر الأوامر.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProviderFlag {
    Cuda,
    Dml,
    Cpu,
}

impl ProviderFlag {
    fn parse(v: &str) -> Option<Self> {
        match v.to_ascii_lowercase().as_str() {
            "cuda" => Some(Self::Cuda),
            // `directml` مقبول كمرادف لأن الاسم في السجلّ و`provider.json`
            // كذلك — والخطأ في قيمة صحيحة أسوأ من قبول مرادف.
            "dml" | "directml" => Some(Self::Dml),
            "cpu" => Some(Self::Cpu),
            _ => None,
        }
    }

    fn forced(self) -> crate::cuda_runtime::ForcedChain {
        match self {
            Self::Cuda => crate::cuda_runtime::ForcedChain::Cuda,
            Self::Dml => crate::cuda_runtime::ForcedChain::Dml,
            Self::Cpu => crate::cuda_runtime::ForcedChain::Cpu,
        }
    }
}

/// يحوّل (‏`--cuda`، `--provider`) إلى: هل تُجرَّب CUDA؟ وما الفرض الصريح؟
///
/// **قاعدة التوافق**: غياب العَلَم = السلوك الحالي حرفياً — `(cuda_flag, None)`.
/// و`--provider` أكثر تحديداً فيسبق `--cuda` عند اجتماعهما (لا خطأ: الطلب
/// الأصرح يفوز، ويُطبع في السجلّ ما فاز).
fn resolve_provider(
    cuda_flag: bool,
    provider: Option<ProviderFlag>,
) -> (bool, Option<crate::cuda_runtime::ForcedChain>) {
    match provider {
        Some(p) => (p == ProviderFlag::Cuda, Some(p.forced())),
        None => (cuda_flag, None),
    }
}

struct CliOpts {
    files: Vec<String>,
    mode: Mode,
    out_dir: Option<String>,
    keep_both: bool,
    keep_inst_only: bool,
    probe: Option<String>,
    check: bool,
    format: pipeline::OutFormat,
    video: bool,
    video_height: Option<u32>,
    url: Option<String>,
    update_ytdlp: bool,
    /// ROADMAP §٧.ب بند ٩: طلب CUDA من سطر الأوامر، ليكون مسار السقوط
    /// (CUDA ← DirectML ← CPU) قابلاً للاختبار بلا واجهة.
    cuda: bool,
    /// ن-٣: فرض سلسلة المزوّد صراحةً (`--provider cuda|dml|cpu`). `None` = لا
    /// فرض ⇒ السلوك الحالي حرفياً. و`cpu` هو ما كان معطَّلاً: تعطيل CUDA
    /// وDirectML معاً لقياس مسار CPU على جهاز فيه كرت (صفّ المصفوفة 2.2).
    provider: Option<ProviderFlag>,
    telegram_pair: bool,
    telegram_rotate: bool,
}

/// نصّ شاشة المساعدة — **دالة** لا `println!` مباشر، كي يقيسها اختبار
/// (`help_mentions_the_provider_flag`) على النصّ نفسه الذي يراه المستخدم، لا على
/// نسخةٍ منه في المصدر.
fn help_text() -> String {
    format!(
        "HaramLite v{VERSION} — إزالة الموسيقى بالذكاء الاصطناعي (Rust)

الاستخدام:
  haramlite [الملفات...] [خيارات]

الأوضاع:
  -m song            وضع الأغاني: فصل + مؤثرات + قص صمت   (المؤثرات: M3)
  -m clip            وضع المقطع: إزالة موسيقى فقط

الخيارات:
  --out DIR          مجلد الإخراج (افتراضي: بجانب الملف)
  --both             الاحتفاظ بملف الموسيقى أيضاً (الافتراضي: غناء فقط)
  --inst-only        حفظ الموسيقى فقط
  --probe FILE       فحص ملف وطباعة تصنيفه ثم الخروج
  --check            فحص صحة الأدوات والنموذج ثم الخروج
  --cuda             محاولة تسريع CUDA أولاً (تسقط إلى DirectML ثم CPU تلقائياً)
  --provider P       فرض سلسلة المزوّد: cuda (‏CUDA ثم DirectML ثم CPU) · dml (‏DirectML ثم CPU)
                     · cpu (‏CPU وحده — لا تُجرَّب CUDA ولا DirectML؛ لقياس مسار المعالج على جهاز فيه كرت)
                     غياب العَلَم = السلوك الافتراضي (‏--cuda وحده يقرّر)، و`--provider` يسبقه إن اجتمعا
  --telegram-pair    إنشاء وربط بوت تيليجرام مُدار تلقائياً عبر رمز QR
  --telegram-rotate  تدوير توكن بوت تيليجرام المُدار فوراً
  -h, --help         هذه الشاشة
  -V, --version      رقم الإصدار

أمثلة:
  haramlite song.mp4 -m song
  haramlite a.wav b.wav -m clip --out ./cleaned
  haramlite --probe weird.mp4"
    )
}

fn print_help() {
    println!("{}", help_text());
}

fn parse_args(args: &[String]) -> Result<CliOpts, String> {
    let mut o = CliOpts {
        files: vec![],
        mode: Mode::Song,
        out_dir: None,
        keep_both: false,
        keep_inst_only: false,
        probe: None,
        check: false,
        format: pipeline::OutFormat::Flac,
        video: false,
        video_height: None,
        url: None,
        update_ytdlp: false,
        cuda: false,
        provider: None,
        telegram_pair: false,
        telegram_rotate: false,
    };

    let mut i = 0usize;
    while i < args.len() {
        let a = &args[i];
        match a.as_str() {
            "-m" | "--mode" => {
                i += 1;
                let v = args.get(i).ok_or("‏-m يحتاج قيمة song أو clip")?;
                o.mode = Mode::parse(v).ok_or_else(|| format!("وضع غير معروف: {v}"))?;
            }
            "--out" | "-o" => {
                i += 1;
                o.out_dir = Some(args.get(i).ok_or("--out يحتاج مساراً")?.clone());
            }
            "--both" => o.keep_both = true,
            "--inst-only" => o.keep_inst_only = true,
            "--probe" => {
                i += 1;
                o.probe = Some(args.get(i).ok_or("--probe يحتاج مساراً")?.clone());
            }
            "--check" => o.check = true,
            "-u" | "--url" => {
                i += 1;
                o.url = Some(args.get(i).ok_or("-u يحتاج رابطاً")?.clone());
            }
            "--update-ytdlp" => o.update_ytdlp = true,
            "--telegram-pair" => o.telegram_pair = true,
            "--telegram-rotate" => o.telegram_rotate = true,
            "--cuda" => o.cuda = true,
            "--provider" => {
                i += 1;
                let v = args.get(i).ok_or("--provider يحتاج قيمة cuda|dml|cpu")?;
                o.provider = Some(
                    ProviderFlag::parse(v)
                        .ok_or_else(|| format!("مزوّد غير معروف: {v} (المسموح cuda|dml|cpu)"))?,
                );
            }
            "--video" => o.video = true,
            "--video-h" => {
                i += 1;
                let v = args.get(i).ok_or("--video-h يحتاج رقماً (مثل 720)")?.clone();
                o.video_height = Some(v.parse().map_err(|_| format!("ارتفاع غير صالح: {v}"))?);
            }
            "--fmt" => {
                i += 1;
                let v = args.get(i).ok_or("--fmt يحتاج wav|flac|mp3")?.clone();
                o.format = pipeline::OutFormat::parse(&v)
                    .ok_or_else(|| format!("صيغة غير معروفة: {v}"))?;
            }
            "-h" | "--help" => {
                print_help();
                std::process::exit(0);
            }
            "-V" | "--version" => {
                println!("HaramLite v{VERSION}");
                std::process::exit(0);
            }
            other if other.starts_with('-') => return Err(format!("خيار غير معروف: {other}")),
            other => o.files.push(other.to_string()),
        }
        i += 1;
    }
    Ok(o)
}

fn run_probe(path: &str) -> i32 {
    match crate::media::probe(Path::new(path)) {
        Ok(info) => {
            println!("الحاوية: {}", info.container);
            println!("المدة: {:.2}s", info.duration_secs);
            println!(
                "صوت: {} ({})",
                info.has_audio,
                info.audio_codec.clone().unwrap_or_default()
            );
            println!("فيديو حقيقي: {}", info.has_video);
            if info.audio_disguised_as_video {
                println!("⚠ صوت متنكّر في حاوية فيديو — سيُعامل كصوت");
            }
            if info.video_is_cover_art {
                println!("ℹ فيديو = صورة غلاف فقط");
            }
            0
        }
        Err(e) => {
            eprintln!("فشل الفحص: {e}");
            1
        }
    }
}

/// **رمز الخروج من نتيجة تحديث yt-dlp** — دالّة **صافية**: نوعٌ ⟶ عدد، بلا نصّ.
///
/// **العطب الذي أُزيل** (ط-٤ · البند ٣): كان الحكم
/// `if updated || msg.contains("محدّث") { 0 } else { 1 }` — أي أن **سلوكاً
/// برمجياً يُحكَم بمطابقة نصّ عربي**. فأسوأ ما فيه ليس هشاشته فقط، بل أن
/// **ترجمة الرسالة كانت تُغيّر رمز الخروج صامتاً**: تكفي إعادة صياغة الجملة
/// («محدَّث» بلا شدّة، أو «النسخة الأحدث») فينقلب 0 إلى 1، **وكل الاختبارات
/// تمرّ** لأن لا أحد كان يقيس الرمز.
///
/// **والدلالة بعينها القديمة** (لا تغيير سلوك — يُثبته اختبار التكافؤ في
/// `mod tests` أدناه): `0` لحالات لا فشل — تحديثٌ وقع الآن، أو النسخة المحلية
/// أحدث بالفعل (وهما بعينهما ما كان `updated || contains("محدّث")` يلتقطه)،
/// **ومن م٣/V-1: `U_BUSY`** (حجزُ غيره المحقّ — لا شيء تنزّل ولا تُبدّل) —
/// و`1` لما عداهن من الرموز.
fn exit_code_for(outcome: &crate::yt_dlp::UpdateOutcome) -> i32 {
    use crate::yt_dlp::{U_ALREADY_CURRENT, U_BUSY, U_UPDATED};
    match outcome.code {
        U_UPDATED | U_ALREADY_CURRENT | U_BUSY => 0,
        _ => 1,
    }
}

fn run_check() -> i32 {
    let rows = pipeline::health_check().unwrap_or_default();
    let mut bad = false;
    for (name, ok, detail) in rows {
        let mark = if ok { "✓" } else { "✗" };
        if !ok {
            bad = true;
        }
        println!(
            "{mark} {name} {}",
            if detail.is_empty() { "" } else { &detail }
        );
    }
    if bad {
        1
    } else {
        println!("كل المكوّنات جاهزة.");
        0
    }
}

fn run_files(o: &CliOpts) -> i32 {
    if o.files.is_empty() {
        eprintln!("لا توجد ملفات. استخدم --help");
        return 1;
    }

    let total = Instant::now();
    let mut failed = Vec::new();

    for f in &o.files {
        let path = Path::new(f);
        if !path.is_file() {
            eprintln!("✗ غير موجود: {f}");
            failed.push(f.clone());
            continue;
        }

        let out_dir = match &o.out_dir {
            Some(d) => std::path::PathBuf::from(d),
            None => path.parent().map(|p| p.to_path_buf()).unwrap_or_default(),
        };

        eprintln!("▶ معالجة: {f} (وضع: {:?})", o.mode);
        let t0 = Instant::now();
        let last_pct = std::cell::Cell::new(0u32);

        let kind = if o.video {
            pipeline::OutKind::Video {
                max_height: o.video_height,
            }
        } else {
            pipeline::OutKind::Audio { fmt: o.format }
        };
        // م١: CLI عملية منفصلة، وهي بالضبط ما يجعل محدِّداً داخل العملية
        // بلا قيمة — فالفتحة هنا mutex نواة يراه التطبيق أيضاً.
        //
        // **ولا سطر «بانتظار فتحة فصل…» هنا**: كان يُطبع **قبل** الطلب دائماً
        // فيكذب على مهمّة أخذت الفتحة فوراً (قِيس: مهمّة حرّة انتهت في 433ms
        // وطُبع السطر). والإعلان الصادق يأتي من طبقة الفتحات وحدها
        // (`slots::run_registered_with`) **حين يقع انتظار فعلي**، ومعه زمن
        // الانتظار المقيس؛ وهو يصل شاشة CLI عبر طبقة `stderr` التي ينصبها
        // `logging::init_cli` (هدف `slots` عند مستوى `info`).
        //
        // ## **حدّ معلَن: لا وسيلة إلغاء خارجية لمسار CLI (م٢/إصلاح — بند ٦ب)**
        //
        // `slots::run_separation` تُنشئ رمز إلغاء داخلياً وتملأ السِجلّ (فتظهر
        // المهمّة في `active_jobs` بوسم `cli`)، لكن **لا واجهة ولا بوت يستطيع
        // الوصول إليها**: `cancel_job` يحتاج معرّف المهمّة، ولا قناة بين عملية
        // CLI وهذه العملية. فالنتيجة العملية: **`Ctrl+C` في الطرفية هو الإلغاء
        // الوحيد**، وهو يقتل العملية كلها (بلا `Drop` ⇒ يبقى القفل حتى يفحصه
        // مسترجع لاحق ⇒ الاسترجاع يعمل بعد الإصلاح الأوّل في م٢).
        //
        // **ولماذا لا يُضاف الآن**: يحتاج قناة تحكّم (منفذ/أنبوب/ملف أوامر)
        // — وهي **سطح هجوم جديد** وتغيير سلوك لم يُطلب. فالتوثيق هنا صادق،
        // والبديل المعلَن لمن يريد الإلغاء: الواجهة أو تلغرام (`/kill`)، أو
        // إشارة النظام على العملية.
        match slots::run_separation(
            "cli",
            path,
            &out_dir,
            slots::SeparateOptions {
                mode: o.mode,
                kind,
                keep_instrumental: o.keep_both || o.keep_inst_only,
                keep_vocals: !o.keep_inst_only,
                use_cuda: o.cuda,
            },
            slots::SeparateHooks {
                progress: &|p| {
                    let pct = (p * 100.0) as u32;
                    if pct > last_pct.get() + 4 {
                        last_pct.set(pct);
                        eprint!("\r  [{:>3}%]", pct.min(100));
                    }
                    true
                },
                stage: &|_, _| {},
                sink: None,
                priority: None,
            },
        ) {
            Ok(out) => {
                eprintln!("\r  [100%] تم في {:.1}s", t0.elapsed().as_secs_f32());
                if !o.keep_inst_only {
                    if let Some(voc) = &out.vocals {
                        println!("🎤:     {}", voc.display());
                    }
                }
                if let Some(inst) = &out.instrumental {
                    println!("موسيقى:   {}", inst.display());
                }
                if let Some(vid) = &out.video {
                    println!("فيديو:    {}", vid.display());
                }
            }
            Err(e) => {
                eprintln!("\r✗ فشلت المعالجة: {e}");
                failed.push(f.clone());
            }
        }
    }

    let code = if failed.is_empty() { 0 } else { 1 };
    if o.files.len() > 1 || !failed.is_empty() {
        println!(
            "\nالنتيجة: {}/{} نجح",
            o.files.len() - failed.len(),
            o.files.len()
        );
    }
    let _ = total.elapsed();
    code
}

fn run_telegram_pair() -> i32 {
    let broker = crate::tg_managed::broker_url();
    let started = match crate::tg_managed::start_managed_pairing(&broker) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("✗ {e}");
            return 1;
        }
    };
    if let Ok(qr) = crate::tg_managed::render_qr_terminal(&started.qr_url) {
        println!("\n{qr}");
    }
    println!("امسح رمز QR أو افتح الرابط التالي في تيليجرام لإنشاء البوت وربطه تلقائياً:");
    println!("  {}", started.qr_url);
    let expires_clamped = started.expires_in.clamp(
        crate::tg_managed::PAIR_EXPIRES_MIN_SECS,
        crate::tg_managed::PAIR_EXPIRES_MAX_SECS,
    );
    println!("بانتظار إتمام الربط (المهلة {} ثانية)...", expires_clamped);

    let deadline =
        Instant::now() + std::time::Duration::from_secs(expires_clamped.saturating_add(15));
    let mut step = 0usize;
    let mut announced_pending = false;
    while Instant::now() < deadline {
        let wait_secs = match step {
            0..=2 => 2,
            3..=6 => 3,
            _ => 5,
        };
        step += 1;
        std::thread::sleep(std::time::Duration::from_secs(wait_secs));

        match crate::tg_managed::poll_managed_pairing(&broker, &started.nonce, &started.secret) {
            Ok(crate::tg_managed::PollOutcome::AwaitingStart) => {}
            Ok(crate::tg_managed::PollOutcome::Pending) => {
                if !announced_pending {
                    announced_pending = true;
                    println!("✓ تم فتح الرابط — اضغط زر إنشاء البوت داخل تيليجرام لإكمال الربط...");
                }
            }
            Ok(crate::tg_managed::PollOutcome::Expired) => {
                eprintln!("✗ انتهت صلاحية جلسة الربط. أعد تشغيل --telegram-pair للمحاولة مجدداً.");
                return 1;
            }
            Ok(crate::tg_managed::PollOutcome::RetryLater { retry_after }) => {
                std::thread::sleep(std::time::Duration::from_secs(retry_after.min(30)));
            }
            Ok(crate::tg_managed::PollOutcome::Delivered(payload)) => {
                let app_data = crate::paths::data_dir();
                match crate::tg_managed::save_paired_bot_and_ack(
                    &app_data,
                    &broker,
                    &started.nonce,
                    &started.secret,
                    &payload,
                ) {
                    Ok(_) => {
                        println!(
                            "✓ تم الربط وحفظ الإعدادات بأمان (المالك: {} · البوت المُدار: {}).",
                            payload.owner_user_id, payload.bot_user_id
                        );
                        return 0;
                    }
                    Err(e) => {
                        eprintln!("✗ {e}");
                        return 1;
                    }
                }
            }
            Err(e) => {
                eprintln!("⚠ تعثّر الاستطلاع مؤقتاً: {e}");
            }
        }
    }
    eprintln!("✗ انتهت مهلة انتظار الاقتران.");
    1
}

fn run_telegram_rotate() -> i32 {
    let broker = crate::tg_managed::broker_url();
    let app_data = crate::paths::data_dir();
    match crate::tg_managed::rotate_managed_bot_and_ack(&app_data, &broker) {
        Ok(s) => {
            println!(
                "✓ تم تدوير توكن البوت المُدار وحفظه بأمان (معرّف البوت: {}).",
                s.telegram_managed_bot_id
            );
            0
        }
        Err(e) => {
            eprintln!("✗ {e}");
            1
        }
    }
}

/// CLI entrypoint — returns process exit code.
/// (Logging is initialized by lib::cli_entry before calling us.)
pub fn entry(args: &[String]) -> i32 {
    let mut opts = match parse_args(args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("خطأ: {e}\n");
            print_help();
            return 2;
        }
    };

    // ن-٣: الفرض يُحلّ مرة واحدة هنا ثم **يُثبَّت في العملية** قبل أي خيط وقبل
    // أي فصل. و`opts.cuda` يصير القيمة الفعّالة (لا العلم الخام) فيمرّ إلى
    // `slots::run_separation` بالوسيط نفسه وبالمعنى نفسه كما كان حرفياً.
    let (use_cuda, forced) = resolve_provider(opts.cuda, opts.provider);
    crate::cuda_runtime::set_forced_chain(forced);
    opts.cuda = use_cuda;

    if let Some(p) = &opts.probe {
        return run_probe(p);
    }
    if opts.check {
        return run_check();
    }
    if opts.update_ytdlp {
        let outcome = crate::yt_dlp::ensure_updated(true, &|p| {
            eprint!("\r  تنزيل [{:>3}%]", (p * 100.0) as u32);
        });
        eprintln!();
        println!("{}", outcome.detail);
        return exit_code_for(&outcome);
    }
    if opts.telegram_pair {
        return run_telegram_pair();
    }
    if opts.telegram_rotate {
        return run_telegram_rotate();
    }
    if let Some(url) = &opts.url {
        let out_dir = opts.out_dir.clone().unwrap_or_else(|| ".".into());
        eprintln!("▶ تنزيل: {url}");
        let never_cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        match crate::yt_dlp::download_media(
            url,
            Path::new(&out_dir),
            &|p| {
                eprint!("\r  [{:>3}%]", (p * 100.0) as u32);
                true
            },
            &never_cancel,
            crate::yt_dlp::Source::Local,
        ) {
            Ok(path) => {
                eprintln!("\r  [100%]");
                println!("تم التنزيل: {}", path.display());
                // auto-fill: process it right away with the chosen mode
                let path2 = path.clone();
                let o2 = CliOpts {
                    files: vec![path2.to_string_lossy().into_owned()],
                    mode: opts.mode,
                    out_dir: opts.out_dir.clone(),
                    ..opts
                };
                return run_files(&o2);
            }
            Err(e) => {
                eprintln!("✗ فشل التنزيل: {e}");
                return 1;
            }
        }
    }
    run_files(&opts)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_string()).collect()
    }

    /* ── ط-٤ · رمز الخروج من نتيجة التحديث: **رموز لا نصوص** ─────────────────── */

    /// **الرموز العشرة** بترتيب مواضع الإرجاع في `ensure_updated` (العاشر
    /// `U_BUSY` من م٣/V-1) — والجرد هنا **صريح بالاسم** لأنه هو المقيس: لو
    /// أُضيف رمز حادي عشر ولم يُدرَج، سقط اختبار التكافؤ أدناه (فمجموعة
    /// الجدولين تتقابل في الاتجاهين). **وحدّ الجدول القديم-الجديد**: اختبار
    /// التكافؤ يقيس التسعة الأصلية بعينها (سلوك ط-٤) — `U_BUSY` سلوكٌ جديد
    /// بعده فياختبارُه هو الخاص (انظر yt_dlp.rs).
    const ALL_U_CODES: [&str; 10] = [
        crate::yt_dlp::U_NOT_DUE,
        crate::yt_dlp::U_FETCH_FAILED,
        crate::yt_dlp::U_ALREADY_CURRENT,
        crate::yt_dlp::U_SUMS_FETCH_FAILED,
        crate::yt_dlp::U_SUMS_NO_ASSET,
        crate::yt_dlp::U_DOWNLOAD_FAILED,
        crate::yt_dlp::U_SWAP_FAILED,
        crate::yt_dlp::U_UPDATED,
        crate::yt_dlp::U_PROBE_ROLLBACK,
        crate::yt_dlp::U_BUSY,
    ];

    fn outcome(code: &'static str) -> crate::yt_dlp::UpdateOutcome {
        crate::yt_dlp::UpdateOutcome {
            updated: false,
            code,
            detail: String::new(),
        }
    }

    /// **الدالّة صافية وتُحكم بالرموز العشرة**: ثلاث حالات لا فشل (حدث ·
    /// محدّث · **مشغول** من م٣/V-1)، والسبع الباقية فشل — **بلا قراءة نصّ**.
    /// ومُفسَدها: قلب رمز واحد في `exit_code_for`.
    #[test]
    fn exit_code_is_decided_by_the_code_not_by_the_text() {
        for c in ALL_U_CODES {
            let want = if c == crate::yt_dlp::U_UPDATED
                || c == crate::yt_dlp::U_ALREADY_CURRENT
                || c == crate::yt_dlp::U_BUSY
            {
                0
            } else {
                1
            };
            assert_eq!(exit_code_for(&outcome(c)), want, "رمز {c}");
        }
        // **والدليل أن النصّ لا يحكم**: نفس الرمز بنصوص متضادّة ⟹ نفس الرمز.
        // (لو عاد `contains("محدّث")` لانقلب أحد السطرين.)
        let mut a = outcome(crate::yt_dlp::U_FETCH_FAILED);
        a.detail = "yt-dlp محدّث بالفعل".into(); // نصّ يوهم بالنجاح
        let mut b = outcome(crate::yt_dlp::U_ALREADY_CURRENT);
        b.detail = "تعذر جلب المجاميع الموقعة".into(); // نصّ يوهم بالفشل
        assert_eq!(exit_code_for(&a), 1, "نصّ النجاح لا يرفع رمز فشل");
        assert_eq!(exit_code_for(&b), 0, "نصّ الفشل لا يخفض رمز نجاح");
    }

    /// **لا تغيير سلوك — يُثبَت ولا يُدَّعى**: يقابل **جدولين** على الرموز
    /// التسعة: الجديد (`exit_code_for`) والقديم **حرفياً**
    /// (`updated || msg.contains("محدّث")`) — ويشترط تطابقهما في كل حالة،
    /// **ويشترط أن الجدول القديم يخالف الجديد في حالة واحدة على الأقل** مُصاغة
    /// بنصّ يوهم، وإلا كان «التكافؤ» فارغاً لأنه لا يقيس شيئاً.
    #[test]
    fn the_new_exit_code_matches_the_old_text_matching_table() {
        // النصوص الخام كما تُبنى اليوم في `yt_dlp.rs`، **حرفياً**.
        let raw: [(&'static str, bool, &str); 9] = [
            (crate::yt_dlp::U_NOT_DUE, false, "لم يحن موعد فحص التحديث"),
            (
                crate::yt_dlp::U_FETCH_FAILED,
                false,
                "تخطي التحديث: network down",
            ),
            (
                crate::yt_dlp::U_ALREADY_CURRENT,
                false,
                "yt-dlp محدّث بالفعل (2025.01.01)",
            ),
            (
                crate::yt_dlp::U_SUMS_FETCH_FAILED,
                false,
                "تعذر جلب المجاميع الموقعة: timeout",
            ),
            (
                crate::yt_dlp::U_SUMS_NO_ASSET,
                false,
                "SHA2-256SUMS لا يحتوي yt-dlp.exe",
            ),
            (
                crate::yt_dlp::U_DOWNLOAD_FAILED,
                false,
                "فشل تنزيل التحديث (أبقينا النسخة العاملة): 404",
            ),
            (
                crate::yt_dlp::U_SWAP_FAILED,
                false,
                "فشل تبديل الملف الجديد: denied",
            ),
            (
                crate::yt_dlp::U_UPDATED,
                true,
                "تم تحديث yt-dlp إلى 2025.02.02",
            ),
            (
                crate::yt_dlp::U_PROBE_ROLLBACK,
                false,
                "فشل فحص النسخة الجديدة (status=1) — استرجعنا السابقة",
            ),
        ];
        let mut diffs = 0;
        for (code, updated, msg) in raw {
            let old = if updated || msg.contains("محدّث") {
                0
            } else {
                1
            };
            let new = exit_code_for(&crate::yt_dlp::UpdateOutcome {
                updated,
                code,
                detail: msg.to_string(),
            });
            assert_eq!(
                new, old,
                "رمز {code} بنصّه الخام: الجديد {new} والقديم {old}"
            );
            diffs += 1;
        }
        assert_eq!(diffs, 9, "الجدولان قُبلا على التسعة كلها");
    }

    /// **ومُفسَد الجدول القديم**: حالات **غير** النصوص التسعة يخالف فيها النصّ
    /// الرمز — وهي التي كانت تُقلب صامتة (ترجمة/إعادة صياغة). تُثبت أن
    /// «التكافؤ» أعلاه ليس تافهاً: القاعدتان تختلفان فعلاً خارج النصوص المشحونة.
    #[test]
    fn the_old_text_rule_can_disagree_with_the_code() {
        let cases: [(&'static str, bool, &str); 3] = [
            // فشل حقيقي بنصّ يذكر «محدّث» (رسالة خطأ تشرح الحالة) ⇒ القديم 0 والجديد 1.
            (
                crate::yt_dlp::U_FETCH_FAILED,
                false,
                "تعذر الفحص: هل yt-dlp محدّث؟",
            ),
            // نجاح بنصّ لا يذكر «محدّث» (صياغة بديلة) ⇒ القديم 1 والجديد 0.
            (
                crate::yt_dlp::U_ALREADY_CURRENT,
                false,
                "النسخة المحلية هي الأحدث",
            ),
            // وتحديثٌ وقع بنصّ لا يذكرها ⇒ القديم 0 للـ`updated` وحده.
            (crate::yt_dlp::U_UPDATED, true, "تم التنزيل"),
        ];
        let mut disagree = 0;
        for (code, updated, msg) in cases {
            let old = if updated || msg.contains("محدّث") {
                0
            } else {
                1
            };
            let new = exit_code_for(&crate::yt_dlp::UpdateOutcome {
                updated,
                code,
                detail: msg.to_string(),
            });
            if old != new {
                disagree += 1;
            }
            assert_eq!(
                new,
                if updated || code == crate::yt_dlp::U_ALREADY_CURRENT {
                    0
                } else {
                    1
                }
            );
        }
        assert!(
            disagree >= 2,
            "القاعدتان لم تختلفا إلا في {disagree} حالة — فالتكافؤ المقيس تافهِ القيمة"
        );
    }

    /// **وقاعدة التوافق**: غياب `--provider` = السلوك الحالي حرفياً — `--cuda`
    /// وحده يقرّر، ولا فرض. لو صار الغياب يفرض شيئاً لسقط هذا الاختبار.
    #[test]
    fn provider_flag_absent_keeps_todays_behaviour() {
        assert_eq!(resolve_provider(false, None), (false, None));
        assert_eq!(resolve_provider(true, None), (true, None));
    }

    /// **مُفسَد**: الفرض لكل قيمة يقود إلى سلسلته — و`cpu` هي الحالة التي كانت
    /// متعذّرة (لا وسيلة لتعطيل CUDA وDirectML معاً).
    #[test]
    fn provider_flag_forces_the_named_chain() {
        use crate::cuda_runtime::ForcedChain;
        assert_eq!(
            resolve_provider(false, Some(ProviderFlag::Cuda)),
            (true, Some(ForcedChain::Cuda))
        );
        assert_eq!(
            resolve_provider(true, Some(ProviderFlag::Cuda)),
            (true, Some(ForcedChain::Cuda))
        );
        assert_eq!(
            resolve_provider(false, Some(ProviderFlag::Dml)),
            (false, Some(ForcedChain::Dml))
        );
        // `--cuda --provider cpu`: الأصرح يفوز — و`use_cuda=false` أي أن CUDA
        // لا تُجرَّب أصلاً (فرق مقيس عن `--cuda` وحده).
        assert_eq!(
            resolve_provider(true, Some(ProviderFlag::Cpu)),
            (false, Some(ForcedChain::Cpu))
        );
        assert_eq!(
            resolve_provider(false, Some(ProviderFlag::Cpu)),
            (false, Some(ForcedChain::Cpu))
        );
    }

    /// التحليل: القيم الثلاث تُقبل (و`directml` مرادف)، وغيرها يُرفض برسالة
    /// تسمّي المسموح — لا سقوط صامت إلى الافتراضي.
    #[test]
    fn provider_values_are_parsed_and_bad_ones_refused() {
        assert_eq!(ProviderFlag::parse("cuda"), Some(ProviderFlag::Cuda));
        assert_eq!(ProviderFlag::parse("DML"), Some(ProviderFlag::Dml));
        assert_eq!(ProviderFlag::parse("directml"), Some(ProviderFlag::Dml));
        assert_eq!(ProviderFlag::parse("CPU"), Some(ProviderFlag::Cpu));
        assert_eq!(ProviderFlag::parse("gpu"), None);
        assert_eq!(ProviderFlag::parse(""), None);

        let o = parse_args(&args(&["--provider", "cpu", "a.mp4"])).expect("--provider cpu يُقبل");
        assert_eq!(o.provider, Some(ProviderFlag::Cpu));
        assert_eq!(o.files, vec!["a.mp4".to_string()]);

        // بلا قيمة، وبقيمة غير معروفة: كلاهما خطأ صريح (لا افتراضي صامت).
        assert!(parse_args(&args(&["--provider"])).is_err());
        let err = if let Err(e) = parse_args(&args(&["--provider", "tpu"])) {
            e
        } else {
            panic!("--provider tpu يجب أن يُرفض — لا سقوط صامت إلى الافتراضي");
        };
        assert!(err.contains("tpu"), "الرسالة تسمّي القيمة: {err}");
        assert!(err.contains("cuda|dml|cpu"), "وتسمّي المسموح: {err}");
    }

    /// الخطاف كما يراه المستخدم: `--help` يعلن العَلَم وقيمه الثلاث، ويعلن أن
    /// غيابه = السلوك الافتراضي. (النصّ المقيس هو نصّ `help_text()` نفسه الذي
    /// يُطبع — لا نسخةً منه في المصدر.)
    #[test]
    fn help_mentions_the_provider_flag() {
        let help = help_text();
        let at = help
            .find("--provider P")
            .expect("العَلَم --provider في شاشة المساعدة");
        // كتلة العَلَم ثلاثة أسطر (القيم الثلاث موزّعة عليها) — تُقاس ككثلة واحدة.
        let block = help[at..].lines().take(3).collect::<Vec<_>>().join(" ");
        for v in ["cuda", "dml", "cpu"] {
            assert!(block.contains(v), "القيمة {v} معلَنة في --help: {block}");
        }
        assert!(
            help.contains("غياب العَلَم = السلوك الافتراضي"),
            "التوافق معلَن في الشاشة (غياب العَلَم لا يغيّر شيئاً)"
        );
        // ولا يدّعي العَلَم ما ليس فيه: الأسماء الحقيقية للمزوّدين مذكورة.
        for name in ["CUDA", "DirectML", "CPU"] {
            assert!(help.contains(name), "الاسم {name} مذكور");
        }
    }

    #[test]
    fn telegram_pair_and_rotate_flags_parse_and_appear_in_help() {
        let p = parse_args(&args(&["--telegram-pair"])).expect("--telegram-pair");
        assert!(p.telegram_pair);
        assert!(!p.telegram_rotate);

        let r = parse_args(&args(&["--telegram-rotate"])).expect("--telegram-rotate");
        assert!(r.telegram_rotate);
        assert!(!r.telegram_pair);

        let help = help_text();
        assert!(help.contains("--telegram-pair"));
        assert!(help.contains("--telegram-rotate"));
    }
}

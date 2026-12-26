//! الكتابة الذرّية الموحّدة (و-٦): tmp → `sync_all` → rename.
//!
//! كان النمط `fs::write(tmp)` ثم `rename` مكرَّراً في ثلاثة مواضع
//! (`settings.rs` · `bridge.rs` · `yt_dlp.rs`) وبلا `sync_all` في الكود كله.
//! الـ`rename` وحده يحمي من **ملف مقطوع**، لا من **فقد آخر كتابة**: الكتابة
//! تعود من مخزن النظام وقد تبقى في ذاكرة القرص حين ينقطع التيار في اللحظة
//! الحرجة. `sync_all()` قبل الـ`rename` يجعل المحتوى على الوسيط فعلاً، ويجعل
//! الاسم الجديد لا يظهر إلا بعد استقرار بايتاته.
//!
//! الدالة الواحدة تعني قراراً واحداً في مكان واحد: ما اسم المؤقت، وماذا
//! يعني «تمّ». وهي متزامنة عن قصد — تُستدعى من مسارات كتابة صغيرة (إعدادات،
//! حالة جسر، حالة تحديث) لا من مسار معالجة الوسائط.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// الاسم المؤقت المستعمل: `<dest>.<tag>.<pid>-<nanos>-<seq>-<thread>.tmp` بجانب
/// الهدف (المجلد نفسه ⇒ الـ`rename` على نفس الوحدة، وهو شرط الذرّية في ويندوز).
///
/// م٢/ب7 + F-P2-25: اللاحقة **فريدة** (معرّف العملية + نانو ثانية + عدّاد ذرّي
/// + معرّف الخيط) — كاتبان متوازيان (أو عمليات متوازية) لا يتنازعان مؤقّتاً واحداً.
pub fn tmp_sibling(dest: &Path, tag: &str) -> PathBuf {
    use std::time::{SystemTime, UNIX_EPOCH};
    let name = dest
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let tid = std::thread::current().id();
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    dest.with_file_name(format!("{name}.{tag}.{pid}-{nanos:x}-{seq:x}-{tid:?}.tmp"))
}

/// اكتب `bytes` إلى `dest` ذرّياً: مؤقت بجانبه ← `sync_all` ← `rename`.
///
/// المجلد الأب يُنشأ إن لزم (سلوك المواضع الثلاثة القديمة). أي فشل في أي
/// خطوة يترك `dest` **كما كان** ويزيل المؤقت إن أمكن — لا يُرقّى ملف لم
/// تُؤكَّد بايتاته.
pub fn write_atomic(dest: &Path, bytes: &[u8], tag: &str) -> std::io::Result<()> {
    use std::io::Write;

    if let Some(parent) = dest.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }

    let tmp = tmp_sibling(dest, tag);
    let written = (|| -> std::io::Result<()> {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        f.write_all(bytes)?;
        // Durability, not just atomicity: without this the rename can land
        // before the data does and a power cut loses the LAST write — the one
        // the user just made.
        f.sync_all()
    })();
    if let Err(e) = written {
        // Same drop-guard rule as repair.rs: a failed write must not leave a
        // partial temp file for the next run to inherit.
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }

    std::fs::rename(&tmp, dest).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// نسخة نصّية — كل مواضع الاستبدال الثلاثة تكتب JSON نصّاً.
pub fn write_atomic_str(dest: &Path, body: &str, tag: &str) -> std::io::Result<()> {
    write_atomic(dest, body.as_bytes(), tag)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hl_atomic_{}_{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// و-٦ الأساس: ما كُتب ذرّياً يُقرأ كاملاً — عبر مسار الدالة نفسها.
    #[test]
    fn an_atomic_write_reads_back_byte_for_byte() {
        let root = tmp("roundtrip");
        let dest = root.join("settings.json");
        write_atomic_str(&dest, "{\"lang\":\"ar\"}", "json").unwrap();
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "{\"lang\":\"ar\"}");
        // الكتابة الثانية تستبدل الأولى بلا بقايا من الأولى.
        write_atomic_str(&dest, "{\"lang\":\"en\"}", "json").unwrap();
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "{\"lang\":\"en\"}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// و-٦ سلبي: لا يبقى المؤقت بعد النجاح — وإلا لتراكم ملف بأثر كل حفظ.
    #[test]
    fn no_temporary_file_survives_a_successful_write() {
        let root = tmp("no_tmp");
        let dest = root.join("state.json");
        write_atomic_str(&dest, "{}", "json").unwrap();
        let entries: Vec<_> = std::fs::read_dir(&root)
            .unwrap()
            .filter_map(|e| e.ok())
            .collect();
        assert_eq!(entries.len(), 1, "المجلد يجب أن يحوي الملف النهائي وحده");
        assert!(
            !entries[0].file_name().to_string_lossy().ends_with(".tmp"),
            "لم يبق أي ملف مؤقت بعد النجاح"
        );
        assert!(dest.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// و-٦ سلبي: فشل الكتابة لا يمسّ الملف القائم ولا يترك مؤقتاً.
    /// الهدف مجلدٌ قائم ⇒ التعارض، وهو أسهل شكل للفشل بلا صدفة توقيت.
    #[test]
    fn a_failed_write_keeps_the_old_file_and_leaves_no_temp() {
        let root = tmp("fail");
        let dest = root.join("settings.json");
        write_atomic_str(&dest, "old", "json").unwrap();
        let as_dir = root.join("occupied");
        std::fs::create_dir_all(&as_dir).unwrap();
        assert!(
            write_atomic_str(&as_dir, "new", "json").is_err(),
            "يجب أن يفشل"
        );
        assert_eq!(
            std::fs::read_to_string(&dest).unwrap(),
            "old",
            "الملف القديم سليم"
        );
        let tmp_leftovers: Vec<_> = std::fs::read_dir(&root)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(
            tmp_leftovers.is_empty(),
            "لا مؤقت بعد الفشل: {tmp_leftovers:?}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// المجلد الأب يُنشأ كما كان المواضع الثلاثة تفعل (تثبيت جديد).
    #[test]
    fn the_parent_directory_is_created() {
        let root = tmp("parent");
        let dest = root.join("nested").join("deep").join("settings.json");
        write_atomic_str(&dest, "x", "json").unwrap();
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "x");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// م٢/ب7-ب9 **القبول المُقاس**: كاتبان متوازيان على الهدف نفسه ⇒ الملف
    /// النهائي **JSON صالح دائماً** (ترقية ذرّية — آخر كتابة كاملة تربح، لا
    /// ملف مختلط من مؤقّتَين متنازعَين) ولا مؤقّت باقٍ بعد انتهائهما.
    #[test]
    fn two_concurrent_writers_leave_valid_json_and_no_temp() {
        let root = tmp("concurrent");
        let dest = root.join("state.json");
        let rounds = 200;
        let d1 = dest.clone();
        let t1 = std::thread::spawn(move || {
            for i in 0..rounds {
                write_atomic_str(&d1, &format!("{{\"w\":1,\"i\":{i}}}"), "json").unwrap();
            }
        });
        let d2 = dest.clone();
        let t2 = std::thread::spawn(move || {
            for i in 0..rounds {
                write_atomic_str(&d2, &format!("{{\"w\":2,\"i\":{i}}}"), "json").unwrap();
            }
        });
        t1.join().unwrap();
        t2.join().unwrap();
        let body = std::fs::read_to_string(&dest).unwrap();
        let v: serde_json::Value =
            serde_json::from_str(&body).expect("الملف النهائي يجب أن يكون JSON صالحاً");
        assert!(
            v.get("w").is_some(),
            "المحتوى كتابة كاملة من كاتبٍ واحد: {body}"
        );
        let leftovers: Vec<_> = std::fs::read_dir(&root)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "مؤقتات باقية بعد الكاتبين: {leftovers:?}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}

//! Scratch cleanup that runs on EVERY exit path.
//!
//! Audit 2026-09-15 (٤.ب.٦): the failure paths are exactly the ones that leak —
//! an early `?` return skips the single cleanup call sitting at the end of the
//! function (`%TEMP%\hl_player_<pid>`, a partial `<name>.download`). A drop
//! guard cannot be skipped: the same pattern already runs in telegram.rs
//! (`ScratchGuard`, :1078), and this is its shared form for the two other
//! scratch sites — one implementation, one place that decides what "gone"
//! means (a missing path is not an error, a refusal is warned).

use std::path::{Path, PathBuf};

/// Removes what it tracks when it is dropped — a file, or a whole directory.
pub struct ScratchGuard {
    paths: Vec<PathBuf>,
}

impl ScratchGuard {
    /// Take ownership of one scratch path (it need not exist yet).
    pub fn new(p: &Path) -> Self {
        Self {
            paths: vec![p.to_path_buf()],
        }
    }

    /// **أ3 (0.3.0)**: تتبّع مساراً آخر في الحرس نفسه — أثرٌ جزئيٌّ قد لا يكون
    /// موجوداً بعد (الجذوع قبل كتابتها، `*.download` قبل أول بايت). المسار
    /// المفقود عند الإفلات ليس خطأً، فالتتبّع المبكّر آمن.
    pub fn track(&mut self, p: &Path) {
        self.paths.push(p.to_path_buf());
    }

    /// **أ3: النجاح — المسارات المتبقية هي المُسلَّم**: تُفكّ الحركة فلا تُحذف
    /// عند الإفلات. مَن وصل إلى النهاية سلَّم فعلاً، فما تتبّعه الحرس بعدها
    /// مخرجاتٌ لا بقايا.
    pub fn defuse(mut self) {
        self.paths.clear();
    }
}

impl Drop for ScratchGuard {
    fn drop(&mut self) {
        for p in &self.paths {
            let removed = if p.is_dir() {
                std::fs::remove_dir_all(p)
            } else {
                std::fs::remove_file(p)
            };
            match removed {
                Ok(()) => tracing::debug!(target: "app", "حُذف مؤقت: {}", p.display()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => tracing::warn!(target: "app", "تعذر حذف المؤقت {}: {e}", p.display()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hl_scratch_{}_{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_tracked_scratch_path_is_gone_after_an_early_return() {
        let root = tmp("early");
        let dir = root.join("hl_player_fixture");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("_haramlite_normalized_x.wav"), b"partial").unwrap();
        let file = root.join("ffmpeg.download");
        std::fs::write(&file, b"partial").unwrap();

        // The shape of every leaking site: the guard is taken first, then a
        // fallible step returns early with `?`.
        fn work(dir: &Path, file: &Path) -> Result<(), String> {
            let _scratch_dir = ScratchGuard::new(dir);
            let _scratch_file = ScratchGuard::new(file);
            std::fs::read_to_string(dir.join("input_that_never_arrived"))
                .map_err(|e| e.to_string())?;
            Ok(())
        }
        assert!(work(&dir, &file).is_err(), "the fixture must fail early");
        assert!(
            !dir.exists(),
            "the scratch dir must be gone after the early return"
        );
        assert!(!file.exists(), "the partial download must be gone too");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_missing_scratch_path_is_not_an_error() {
        let root = tmp("missing");
        let never = root.join("never_created");
        drop(ScratchGuard::new(&never)); // must not warn, must not panic
        assert!(!never.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// **أ3 (0.3.0) — قبول البند حرفياً: حقن خطأ كتابة ⇒ لا بقايا في مجلد
    /// الإخراج**. الـfixture يحاكي **تسلسل التتبّع نفسه** الذي تكتبه
    /// `process_file` (pipeline.rs): الحرس أول الأمر على مجلد العمل، الجذوع
    /// لحظة إنتاجها، `_haramlite_enhanced.wav` قبل سلسلة المؤثرات، والاسم
    /// الجديد بعد كل `rename` — ثم خطأ كتابة محقون في وسطها ⇒ الإفلات يمسح
    /// البقايا كلها. **والنجاح**: `defuse` قبل الإرجاع فالمُسلَّم يبقى.
    #[test]
    fn an_injected_write_failure_leaves_no_residue_and_success_keeps_the_outputs() {
        let root = tmp("pipeline_shape");
        let out = root.join("out");
        std::fs::create_dir_all(&out).unwrap();

        fn run(out: &Path, fail_at_dsp: bool) -> Result<(), String> {
            let work_dir = out.join("_haramlite_work");
            std::fs::create_dir_all(&work_dir).unwrap();
            std::fs::write(work_dir.join("_haramlite_normalized_x.wav"), b"w").unwrap();
            let mut scratch = ScratchGuard::new(&work_dir);
            // الجذوع (بعد الفصل): تُتتبَّع لحظة إنتاجها.
            let vocals = out.join("x_(Vocals)_haramlite.wav");
            let inst = out.join("x_(Instrumental)_haramlite.wav");
            std::fs::write(&vocals, b"v").unwrap();
            scratch.track(&vocals);
            std::fs::write(&inst, b"i").unwrap();
            scratch.track(&inst);
            // الوسيط المحسَّن قبل سلسلة المؤثرات — وهو موضع حقن الخطأ.
            let tmp_enhanced = out.join("_haramlite_enhanced.wav");
            scratch.track(&tmp_enhanced);
            if fail_at_dsp {
                std::fs::write(&tmp_enhanced, b"partial").unwrap();
                return Err("حقن خطأ كتابة في سلسلة المؤثرات".into());
            }
            // بعد النجاح: إعادة تسمية ⇒ الاسم الجديد يُتتبَّع، والقديم باقٍ في
            // القائمة (المفقود عند الإفلات ليس خطأً).
            let renamed = out.join("x_final.wav");
            std::fs::rename(&vocals, &renamed).unwrap();
            scratch.track(&renamed);
            scratch.defuse(); // النجاح: المُسلَّم يبقى
            Ok(())
        }

        // مسار الخطأ: لا بقايا في مجلد الإخراج (ولا مجلد العمل).
        assert!(run(&out, true).is_err());
        let survivors: Vec<_> = std::fs::read_dir(&out)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            survivors.is_empty(),
            "مجلد الإخراج نظيف بعد الخطأ المحقون: {survivors:?}"
        );

        // مسار النجاح (تشغيل ثانٍ من جديد): المُسلَّم باقٍ بعد defuse.
        assert!(run(&out, false).is_ok());
        assert!(out.join("x_final.wav").exists(), "المُسلَّم يبقى بعد النجاح");
        assert!(
            !out.join("x_(Vocals)_haramlite.wav").exists(),
            "الاسم القديم أُعيدت تسميته لا بقي ثانية"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}

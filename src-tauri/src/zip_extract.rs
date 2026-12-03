//! البند 12.2 (0.3.2): فكّ أرشيفات ZIP بأمان في Rust الخالص (بلا كريت `zip` المعرّض لثغرات)
//! مع التحقّق من التوقيع وCRC-32 وحماية `zip-slip` وسقوف مكافحة قنابل الضغط والروابط الرمزية.

use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use crc32fast::Hasher;
use flate2::read::DeflateDecoder;

const EOCD_SIG: [u8; 4] = [0x50, 0x4b, 0x05, 0x06];
const CD_SIG: [u8; 4] = [0x50, 0x4b, 0x01, 0x02];
const LFH_SIG: [u8; 4] = [0x50, 0x4b, 0x03, 0x04];

const MAX_ZIP_ENTRIES: usize = 4096;
const MAX_ENTRY_BYTES: u64 = 128 * 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 200 * 1024 * 1024;

#[derive(Debug)]
struct CdEntry {
    name: String,
    is_dir: bool,
    method: u16,
    crc32: u32,
    compressed_size: u64,
    uncompressed_size: u64,
    local_header_offset: u64,
}

fn u16_le(b: &[u8]) -> u16 {
    u16::from_le_bytes([b[0], b[1]])
}

fn u32_le(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

fn is_windows_reserved_stem(comp: &str) -> bool {
    let trimmed = comp.trim_end_matches([' ', '.']);
    let stem = trimmed
        .split('.')
        .next()
        .unwrap_or(trimmed)
        .trim_end_matches([' ', '.']);
    matches!(
        stem.to_ascii_uppercase().as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

pub(crate) fn sanitize_entry_rel_path(name: &str) -> Result<(PathBuf, bool), String> {
    if name.is_empty() {
        return Err("مدخل ZIP فارغ الاسم".into());
    }
    if name.starts_with('/') || name.starts_with('\\') {
        return Err(format!("مسار مطلق مرفوض في أرشيف ZIP: {name}"));
    }
    if name.contains(':') || name.chars().any(|c| (c as u32) < 0x20) {
        return Err(format!("محرف غير آمن مرفوض في اسم ملف ZIP: {name}"));
    }
    let is_dir = name.ends_with('/') || name.ends_with('\\');
    let mut rel = PathBuf::new();
    for seg in name.split(['/', '\\']) {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(format!("محاولة اجتياز مسار (zip-slip) مرفوضة: {name}"));
        }
        if seg.ends_with(' ') || seg.ends_with('.') {
            return Err(format!(
                "لاحقة مسار ويندوز غير صالحة مرفوضة في أرشيف ZIP: {name}"
            ));
        }
        if seg
            .chars()
            .any(|c| matches!(c, '<' | '>' | '"' | '|' | '?' | '*'))
        {
            return Err(format!(
                "محرف غير مسموح في اسم ملف ويندوز مرفوض في ZIP: {name}"
            ));
        }
        if is_windows_reserved_stem(seg) {
            return Err(format!("اسم ملف محجوز مرفوض في أرشيف ZIP: {name}"));
        }
        rel.push(seg);
    }
    if rel.as_os_str().is_empty() && !is_dir {
        return Err(format!("اسم ملف غير صالح في أرشيف ZIP: {name}"));
    }
    Ok((rel, is_dir))
}

fn norm_zip_key(rel: &Path) -> String {
    rel.to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase()
}

fn find_eocd(f: &mut File, file_len: u64) -> Result<(u64, u16, u64, u64), String> {
    if file_len < 22 {
        return Err("أرشيف ZIP أصغر من ترويسة النهاية".into());
    }
    let tail_len = file_len.min(65_535 + 22) as usize;
    let tail_start = file_len - tail_len as u64;
    f.seek(SeekFrom::Start(tail_start))
        .map_err(|e| format!("تعذّر قراءة نهاية ZIP: {e}"))?;
    let mut tail = vec![0u8; tail_len];
    f.read_exact(&mut tail)
        .map_err(|e| format!("تعذّر قراءة نهاية ZIP: {e}"))?;

    for i in (0..=tail_len.saturating_sub(22)).rev() {
        if tail[i..i + 4] != EOCD_SIG {
            continue;
        }
        let comment_len = u16_le(&tail[i + 20..i + 22]) as usize;
        if i + 22 + comment_len != tail_len {
            continue;
        }
        let disk_no = u16_le(&tail[i + 4..i + 6]);
        let cd_disk = u16_le(&tail[i + 6..i + 8]);
        let entries_disk = u16_le(&tail[i + 8..i + 10]);
        let total_entries = u16_le(&tail[i + 10..i + 12]);
        let cd_size = u32_le(&tail[i + 12..i + 16]) as u64;
        let cd_offset = u32_le(&tail[i + 16..i + 20]) as u64;

        if disk_no != 0 || cd_disk != 0 || entries_disk != total_entries {
            return Err("أرشيفات ZIP متعدّدة الأقراص غير مدعومة".into());
        }
        if total_entries == u16::MAX || cd_size == u32::MAX as u64 || cd_offset == u32::MAX as u64 {
            return Err("أرشيفات ZIP64 غير مدعومة".into());
        }
        let eocd_pos = tail_start + i as u64;
        if cd_offset.saturating_add(cd_size) > eocd_pos {
            return Err("حدود الدليل المركزي في ZIP غير صالحة".into());
        }
        return Ok((eocd_pos, total_entries, cd_size, cd_offset));
    }

    Err("لم يُعثر على سجل نهاية الدليل المركزي في ZIP".into())
}

fn parse_central_directory(
    f: &mut File,
    total_entries: u16,
    cd_size: u64,
    cd_offset: u64,
) -> Result<Vec<CdEntry>, String> {
    if total_entries as usize > MAX_ZIP_ENTRIES {
        return Err(format!(
            "عدد ملفات ZIP ({total_entries}) يتجاوز السقف ({MAX_ZIP_ENTRIES})"
        ));
    }
    if cd_size > 16 * 1024 * 1024 {
        return Err("الدليل المركزي في ZIP أكبر من السقف المسموح".into());
    }
    f.seek(SeekFrom::Start(cd_offset))
        .map_err(|e| format!("تعذّر قراءة الدليل المركزي في ZIP: {e}"))?;
    let mut cd = vec![0u8; cd_size as usize];
    f.read_exact(&mut cd)
        .map_err(|e| format!("تعذّر قراءة الدليل المركزي في ZIP: {e}"))?;

    let mut pos = 0usize;
    let mut out = Vec::with_capacity(total_entries as usize);
    let mut total_uncompressed = 0u64;
    let mut seen_files: HashSet<String> = HashSet::new();
    let mut seen_dirs: HashSet<String> = HashSet::new();
    let mut file_ancestors: HashSet<String> = HashSet::new();

    for _ in 0..total_entries {
        if pos + 46 > cd.len() || cd[pos..pos + 4] != CD_SIG {
            return Err("سجل تالف في الدليل المركزي لـ ZIP".into());
        }
        let version_made_by = u16_le(&cd[pos + 4..pos + 6]);
        let flags = u16_le(&cd[pos + 8..pos + 10]);
        let method = u16_le(&cd[pos + 10..pos + 12]);
        let crc32 = u32_le(&cd[pos + 16..pos + 20]);
        let compressed_size = u32_le(&cd[pos + 20..pos + 24]) as u64;
        let uncompressed_size = u32_le(&cd[pos + 24..pos + 28]) as u64;
        let name_len = u16_le(&cd[pos + 28..pos + 30]) as usize;
        let extra_len = u16_le(&cd[pos + 30..pos + 32]) as usize;
        let comment_len = u16_le(&cd[pos + 32..pos + 34]) as usize;
        let ext_attrs = u32_le(&cd[pos + 38..pos + 42]);
        let local_header_offset = u32_le(&cd[pos + 42..pos + 46]) as u64;

        let name_start = pos + 46;
        let rec_end = name_start
            .saturating_add(name_len)
            .saturating_add(extra_len)
            .saturating_add(comment_len);
        if rec_end > cd.len() {
            return Err("مدخل مبتور في الدليل المركزي لـ ZIP".into());
        }
        let name = String::from_utf8(cd[name_start..name_start + name_len].to_vec())
            .map_err(|_| "اسم ملف غير UTF-8 في أرشيف ZIP".to_string())?;

        // Reject encrypted files.
        if (flags & 0x0001) != 0 {
            return Err(format!("ملف مشفّر مرفوض في أرشيف ZIP: {name}"));
        }
        // Reject symlinks unconditionally and special POSIX file types (FIFO/device/socket).
        let posix_ftype = (ext_attrs >> 16) & 0o170000;
        if posix_ftype == 0o120000 {
            return Err(format!("رابط رمزي مرفوض في أرشيف ZIP: {name}"));
        }
        if (version_made_by >> 8) == 3
            && posix_ftype != 0
            && posix_ftype != 0o100000
            && posix_ftype != 0o040000
        {
            return Err(format!(
                "نوع ملف POSIX غير عادي ({posix_ftype:#o}) مرفوض في أرشيف ZIP: {name}"
            ));
        }
        if uncompressed_size > MAX_ENTRY_BYTES {
            return Err(format!(
                "حجم الملف {name} ({uncompressed_size}) يتجاوز السقف المسموح ({MAX_ENTRY_BYTES})"
            ));
        }
        total_uncompressed = total_uncompressed
            .checked_add(uncompressed_size)
            .filter(|&tot| tot <= MAX_TOTAL_BYTES)
            .ok_or_else(|| {
                format!("إجمالي حجم فكّ أرشيف ZIP يتجاوز السقف المسموح ({MAX_TOTAL_BYTES})")
            })?;

        let (rel, is_dir) = sanitize_entry_rel_path(&name)?;
        if is_dir {
            if !rel.as_os_str().is_empty() {
                let key = norm_zip_key(&rel);
                if seen_files.contains(&key) {
                    return Err(format!("مسار مكرّر أو متعارض مرفوض في أرشيف ZIP: {name}"));
                }
                seen_dirs.insert(key);
            }
        } else {
            let key = norm_zip_key(&rel);
            if seen_files.contains(&key)
                || seen_dirs.contains(&key)
                || file_ancestors.contains(&key)
            {
                return Err(format!("مسار مكرّر أو متعارض مرفوض في أرشيف ZIP: {name}"));
            }
            for anc in rel.ancestors().skip(1) {
                if anc.as_os_str().is_empty() {
                    continue;
                }
                let anc_key = norm_zip_key(anc);
                if seen_files.contains(&anc_key) {
                    return Err(format!("مسار مكرّر أو متعارض مرفوض في أرشيف ZIP: {name}"));
                }
                file_ancestors.insert(anc_key);
            }
            seen_files.insert(key);
        }
        if !is_dir && method != 0 && method != 8 {
            return Err(format!("خوارزمية ضغط غير مدعومة ({method}) للملف {name}"));
        }
        if !is_dir && method == 0 && compressed_size != uncompressed_size {
            return Err(format!("تناقض حجم Stored للملف {name} في أرشيف ZIP"));
        }

        out.push(CdEntry {
            name,
            is_dir,
            method,
            crc32,
            compressed_size,
            uncompressed_size,
            local_header_offset,
        });
        pos = rec_end;
    }

    Ok(out)
}

fn copy_verified<R: Read>(
    mut reader: R,
    out_file: &mut File,
    expected_len: u64,
    expected_crc32: u32,
    total_written: &mut u64,
    entry_name: &str,
) -> Result<(), String> {
    let mut hasher = Hasher::new();
    let mut written = 0u64;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("فشل فكّ ضغط {entry_name}: {e}"))?;
        if n == 0 {
            break;
        }
        let next = written
            .checked_add(n as u64)
            .ok_or_else(|| format!("تجاوز الحجم المعلن لـ {entry_name}"))?;
        if next > expected_len || next > MAX_ENTRY_BYTES {
            return Err(format!(
                "حجم البيانات المفكوكة لـ {entry_name} يتجاوز المعلن ({expected_len})"
            ));
        }
        let next_total = total_written
            .checked_add(n as u64)
            .filter(|&tot| tot <= MAX_TOTAL_BYTES)
            .ok_or_else(|| {
                format!("إجمالي حجم فكّ أرشيف ZIP يتجاوز السقف المسموح ({MAX_TOTAL_BYTES})")
            })?;
        out_file
            .write_all(&buf[..n])
            .map_err(|e| format!("تعذّرت كتابة {entry_name}: {e}"))?;
        hasher.update(&buf[..n]);
        written = next;
        *total_written = next_total;
    }
    if written != expected_len {
        return Err(format!(
            "حجم {entry_name} المفكوك ({written}) لا يطابق المعلن ({expected_len})"
        ));
    }
    let actual_crc = hasher.finalize();
    if actual_crc != expected_crc32 {
        return Err(format!(
            "بصمة CRC-32 للملف {entry_name} غير مطابقة ({actual_crc:#010x} != {expected_crc32:#010x})"
        ));
    }
    Ok(())
}

/// فكّ أرشيف ZIP إلى `dest_dir` مع التحقّق الكامل من المسار والضغط وCRC-32 والأحجام.
pub fn extract_zip_safely(zip_path: &Path, dest_dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut f = File::open(zip_path)
        .map_err(|e| format!("تعذّر فتح أرشيف ZIP {}: {e}", zip_path.display()))?;
    let file_len = f
        .metadata()
        .map_err(|e| format!("تعذّر قراءة حجم أرشيف ZIP: {e}"))?
        .len();

    let (_eocd_pos, total_entries, cd_size, cd_offset) = find_eocd(&mut f, file_len)?;
    let entries = parse_central_directory(&mut f, total_entries, cd_size, cd_offset)?;

    std::fs::create_dir_all(dest_dir)
        .map_err(|e| format!("تعذّر إنشاء مجلد الفكّ {}: {e}", dest_dir.display()))?;

    let mut extracted = Vec::new();
    let mut actual_total_written = 0u64;
    for entry in entries {
        let (rel, _) = sanitize_entry_rel_path(&entry.name)?;
        if entry.is_dir {
            if !rel.as_os_str().is_empty() {
                let d = dest_dir.join(&rel);
                std::fs::create_dir_all(&d)
                    .map_err(|e| format!("تعذّر إنشاء المجلد {}: {e}", d.display()))?;
            }
            continue;
        }

        let target = dest_dir.join(&rel);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("تعذّر إنشاء المجلد الأب {}: {e}", parent.display()))?;
        }

        if entry.local_header_offset.saturating_add(30) > cd_offset {
            return Err(format!("إزاحة غير صالحة للملف {}", entry.name));
        }
        f.seek(SeekFrom::Start(entry.local_header_offset))
            .map_err(|e| format!("تعذّر قراءة ترويسة {}: {e}", entry.name))?;
        let mut lfh = [0u8; 30];
        f.read_exact(&mut lfh)
            .map_err(|e| format!("تعذّر قراءة ترويسة {}: {e}", entry.name))?;
        if lfh[0..4] != LFH_SIG {
            return Err(format!("ترويسة ملف غير صالحة لـ {}", entry.name));
        }
        let lfh_method = u16_le(&lfh[8..10]);
        if lfh_method != entry.method {
            return Err(format!(
                "تناقض طريقة الضغط في ترويسة {} ({lfh_method} != {})",
                entry.name, entry.method
            ));
        }
        let lfh_name_len = u16_le(&lfh[26..28]) as u64;
        let lfh_extra_len = u16_le(&lfh[28..30]) as u64;
        let data_start = entry
            .local_header_offset
            .checked_add(30 + lfh_name_len + lfh_extra_len)
            .ok_or_else(|| format!("تجاوز إزاحة البيانات لـ {}", entry.name))?;
        if data_start.saturating_add(entry.compressed_size) > cd_offset {
            return Err(format!("بيانات مضغوطة تتجاوز الدليل لـ {}", entry.name));
        }
        f.seek(SeekFrom::Start(data_start))
            .map_err(|e| format!("تعذّر الانتقال إلى بيانات {}: {e}", entry.name))?;

        let mut out_file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
            .map_err(|e| format!("تعذّر إنشاء {}: {e}", target.display()))?;
        let limited = (&mut f).take(entry.compressed_size);
        match entry.method {
            0 => copy_verified(
                limited,
                &mut out_file,
                entry.uncompressed_size,
                entry.crc32,
                &mut actual_total_written,
                &entry.name,
            )?,
            8 => {
                let dec = DeflateDecoder::new(limited);
                copy_verified(
                    dec,
                    &mut out_file,
                    entry.uncompressed_size,
                    entry.crc32,
                    &mut actual_total_written,
                    &entry.name,
                )?;
            }
            m => return Err(format!("طريقة ضغط غير مدعومة ({m}) للملف {}", entry.name)),
        }
        out_file
            .flush()
            .map_err(|e| format!("تعذّر إفراغ {}: {e}", target.display()))?;
        extracted.push(target);
    }

    Ok(extracted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::DeflateEncoder;
    use flate2::Compression;

    struct TestEntry<'a> {
        name: &'a str,
        data: &'a [u8],
        deflate: bool,
        crc_override: Option<u32>,
        ext_attrs: u32,
        uncomp_override: Option<u32>,
    }

    fn build_test_zip(entries: &[TestEntry<'_>]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut cd = Vec::new();

        for e in entries {
            let offset = out.len() as u32;
            let name_bytes = e.name.as_bytes();
            let comp = if e.deflate {
                let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
                enc.write_all(e.data).unwrap();
                enc.finish().unwrap()
            } else {
                e.data.to_vec()
            };
            let method: u16 = if e.deflate { 8 } else { 0 };
            let mut hasher = Hasher::new();
            hasher.update(e.data);
            let crc = e.crc_override.unwrap_or_else(|| hasher.finalize());
            let uncomp_len = e.uncomp_override.unwrap_or(e.data.len() as u32);
            let comp_len = comp.len() as u32;

            // Local file header
            out.extend_from_slice(&LFH_SIG);
            out.extend_from_slice(&20u16.to_le_bytes()); // version needed
            out.extend_from_slice(&0u16.to_le_bytes()); // flags
            out.extend_from_slice(&method.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // time
            out.extend_from_slice(&0u16.to_le_bytes()); // date
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&comp_len.to_le_bytes());
            out.extend_from_slice(&uncomp_len.to_le_bytes());
            out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // extra len
            out.extend_from_slice(name_bytes);
            out.extend_from_slice(&comp);

            // Central directory header
            cd.extend_from_slice(&CD_SIG);
            cd.extend_from_slice(&0x031Eu16.to_le_bytes()); // made by Unix
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&method.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&crc.to_le_bytes());
            cd.extend_from_slice(&comp_len.to_le_bytes());
            cd.extend_from_slice(&uncomp_len.to_le_bytes());
            cd.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes()); // extra
            cd.extend_from_slice(&0u16.to_le_bytes()); // comment
            cd.extend_from_slice(&0u16.to_le_bytes()); // disk start
            cd.extend_from_slice(&0u16.to_le_bytes()); // int attrs
            cd.extend_from_slice(&e.ext_attrs.to_le_bytes());
            cd.extend_from_slice(&offset.to_le_bytes());
            cd.extend_from_slice(name_bytes);
        }

        let cd_offset = out.len() as u32;
        let cd_size = cd.len() as u32;
        out.extend_from_slice(&cd);

        // EOCD
        let count = entries.len() as u16;
        out.extend_from_slice(&EOCD_SIG);
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    fn tmp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hl_zip_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn extracts_stored_and_deflated_entries_with_nested_dirs() {
        let root = tmp_dir("valid");
        let zip_path = root.join("test.zip");
        let dest = root.join("out");
        let raw_bytes = build_test_zip(&[
            TestEntry {
                name: "_internal/",
                data: b"",
                deflate: false,
                crc_override: None,
                ext_attrs: 0,
                uncomp_override: None,
            },
            TestEntry {
                name: "yt-dlp.exe",
                data: b"MZ_FAKE_EXE_PAYLOAD",
                deflate: false,
                crc_override: None,
                ext_attrs: 0,
                uncomp_override: None,
            },
            TestEntry {
                name: "_internal/base_library.zip",
                data: b"deflated nested payload content repeated repeated repeated",
                deflate: true,
                crc_override: None,
                ext_attrs: 0,
                uncomp_override: None,
            },
        ]);
        std::fs::write(&zip_path, raw_bytes).unwrap();

        let files = extract_zip_safely(&zip_path, &dest).unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(
            std::fs::read(dest.join("yt-dlp.exe")).unwrap(),
            b"MZ_FAKE_EXE_PAYLOAD"
        );
        assert_eq!(
            std::fs::read(dest.join("_internal").join("base_library.zip")).unwrap(),
            b"deflated nested payload content repeated repeated repeated"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_zip_slip_symlinks_crc_mismatch_and_size_overflow() {
        let root = tmp_dir("rejects");
        let zip_path = root.join("bad.zip");
        let dest = root.join("out");

        // 1. Zip-slip
        for bad_name in [
            "../escape.txt",
            "/abs.txt",
            "C:\\evil.txt",
            "a/../b/../../out.txt",
        ] {
            let bytes = build_test_zip(&[TestEntry {
                name: bad_name,
                data: b"pwn",
                deflate: false,
                crc_override: None,
                ext_attrs: 0,
                uncomp_override: None,
            }]);
            std::fs::write(&zip_path, bytes).unwrap();
            let err = extract_zip_safely(&zip_path, &dest).expect_err("zip-slip must fail");
            assert!(err.contains("مرفوض") || err.contains("اجتياز"), "{err}");
            assert!(!root.join("escape.txt").exists());
        }

        // 2. Unix symlink
        let sym_bytes = build_test_zip(&[TestEntry {
            name: "sym.txt",
            data: b"/etc/passwd",
            deflate: false,
            crc_override: None,
            ext_attrs: 0o120777u32 << 16,
            uncomp_override: None,
        }]);
        std::fs::write(&zip_path, sym_bytes).unwrap();
        let err = extract_zip_safely(&zip_path, &dest).expect_err("symlink must fail");
        assert!(err.contains("رمزي"), "{err}");

        // 3. CRC mismatch
        let bad_crc = build_test_zip(&[TestEntry {
            name: "corrupt.bin",
            data: b"hello world",
            deflate: true,
            crc_override: Some(0xDEADBEEF),
            ext_attrs: 0,
            uncomp_override: None,
        }]);
        std::fs::write(&zip_path, bad_crc).unwrap();
        let err = extract_zip_safely(&zip_path, &dest).expect_err("crc mismatch must fail");
        assert!(err.contains("CRC-32"), "{err}");

        // 4. Uncompressed size cap overflow
        let huge = build_test_zip(&[TestEntry {
            name: "huge.bin",
            data: b"tiny",
            deflate: false,
            crc_override: None,
            ext_attrs: 0,
            uncomp_override: Some((MAX_ENTRY_BYTES as u32) + 1),
        }]);
        std::fs::write(&zip_path, huge).unwrap();
        let err = extract_zip_safely(&zip_path, &dest).expect_err("size cap must fail");
        assert!(err.contains("السقف"), "{err}");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_duplicate_entries_case_insensitive_and_file_dir_collisions() {
        let root = tmp_dir("dups");
        let zip_path = root.join("dups.zip");
        let dest = root.join("out");

        // 1. Exact duplicate
        let dup = build_test_zip(&[
            TestEntry {
                name: "same.txt",
                data: b"first",
                deflate: false,
                crc_override: None,
                ext_attrs: 0,
                uncomp_override: None,
            },
            TestEntry {
                name: "same.txt",
                data: b"second",
                deflate: false,
                crc_override: None,
                ext_attrs: 0,
                uncomp_override: None,
            },
        ]);
        std::fs::write(&zip_path, dup).unwrap();
        let err = extract_zip_safely(&zip_path, &dest).expect_err("duplicate must fail");
        assert!(err.contains("مكرّر"), "{err}");

        // 2. Case-insensitive duplicate on Windows
        let ci_dup = build_test_zip(&[
            TestEntry {
                name: "Foo.txt",
                data: b"a",
                deflate: false,
                crc_override: None,
                ext_attrs: 0,
                uncomp_override: None,
            },
            TestEntry {
                name: "foo.txt",
                data: b"b",
                deflate: false,
                crc_override: None,
                ext_attrs: 0,
                uncomp_override: None,
            },
        ]);
        std::fs::write(&zip_path, ci_dup).unwrap();
        let err = extract_zip_safely(&zip_path, &dest).expect_err("case collision must fail");
        assert!(err.contains("مكرّر") || err.contains("متعارض"), "{err}");

        // 3. File-vs-dir collision (`sub` file + `sub/a.txt`)
        let col = build_test_zip(&[
            TestEntry {
                name: "sub",
                data: b"file",
                deflate: false,
                crc_override: None,
                ext_attrs: 0,
                uncomp_override: None,
            },
            TestEntry {
                name: "sub/a.txt",
                data: b"child",
                deflate: false,
                crc_override: None,
                ext_attrs: 0,
                uncomp_override: None,
            },
        ]);
        std::fs::write(&zip_path, col).unwrap();
        let err = extract_zip_safely(&zip_path, &dest).expect_err("file/dir collision must fail");
        assert!(err.contains("مكرّر") || err.contains("متعارض"), "{err}");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_deceptive_deflate_bomb_ads_and_windows_reserved_names() {
        let root = tmp_dir("bomb_ads");
        let zip_path = root.join("bad2.zip");
        let dest = root.join("out");

        // Deceptive deflate: CD declares 4 bytes, actual compressed stream inflates to 256 bytes.
        let deceptive = build_test_zip(&[TestEntry {
            name: "bomb.bin",
            data: &[b'A'; 256],
            deflate: true,
            crc_override: None,
            ext_attrs: 0,
            uncomp_override: Some(4),
        }]);
        std::fs::write(&zip_path, deceptive).unwrap();
        let err = extract_zip_safely(&zip_path, &dest).expect_err("deceptive bomb must fail");
        assert!(err.contains("يتجاوز"), "{err}");

        // NTFS ADS, reserved stems (NUL, CON .txt), trailing dot/space, control char
        for bad_name in ["foo.txt:ads", "NUL", "CON .txt", "trail.", "bad\0name"] {
            let bytes = build_test_zip(&[TestEntry {
                name: bad_name,
                data: b"x",
                deflate: false,
                crc_override: None,
                ext_attrs: 0,
                uncomp_override: None,
            }]);
            std::fs::write(&zip_path, bytes).unwrap();
            let err = extract_zip_safely(&zip_path, &dest).expect_err("unsafe name must fail");
            assert!(err.contains("مرفوض"), "{bad_name}: {err}");
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn extracts_entry_with_data_descriptor_zero_local_header() {
        let root = tmp_dir("dd");
        let zip_path = root.join("dd.zip");
        let dest = root.join("out");

        let payload = b"central-directory-authoritative-payload";
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
        enc.write_all(payload).unwrap();
        let comp = enc.finish().unwrap();
        let mut hasher = Hasher::new();
        hasher.update(payload);
        let crc = hasher.finalize();

        let name = b"nested/dd.bin";
        let mut out = Vec::new();
        // LFH with flag 0x0008 (Data Descriptor) and 0/0/0 in crc/comp/uncomp
        out.extend_from_slice(&LFH_SIG);
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0x0008u16.to_le_bytes());
        out.extend_from_slice(&8u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // crc = 0
        out.extend_from_slice(&0u32.to_le_bytes()); // comp = 0
        out.extend_from_slice(&0u32.to_le_bytes()); // uncomp = 0
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name);
        out.extend_from_slice(&comp);
        // Optional 16-byte Data Descriptor immediately after data
        out.extend_from_slice(&[0x50, 0x4b, 0x07, 0x08]);
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(comp.len() as u32).to_le_bytes());
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());

        let cd_offset = out.len() as u32;
        let mut cd = Vec::new();
        cd.extend_from_slice(&CD_SIG);
        cd.extend_from_slice(&0x031Eu16.to_le_bytes());
        cd.extend_from_slice(&20u16.to_le_bytes());
        cd.extend_from_slice(&0x0008u16.to_le_bytes());
        cd.extend_from_slice(&8u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&crc.to_le_bytes());
        cd.extend_from_slice(&(comp.len() as u32).to_le_bytes());
        cd.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        cd.extend_from_slice(&(name.len() as u16).to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u32.to_le_bytes());
        cd.extend_from_slice(&0u32.to_le_bytes());
        cd.extend_from_slice(name);
        let cd_size = cd.len() as u32;
        out.extend_from_slice(&cd);

        out.extend_from_slice(&EOCD_SIG);
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());

        std::fs::write(&zip_path, out).unwrap();
        let files = extract_zip_safely(&zip_path, &dest).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(
            std::fs::read(dest.join("nested").join("dd.bin")).unwrap(),
            payload
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}

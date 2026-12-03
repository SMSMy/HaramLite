import crypto from 'crypto';
import fs from 'fs';
import https from 'https';
import path from 'path';
import zlib from 'zlib';

// ── vc_redist (unchanged behavior) ──────────────────────────────────────
const redistUrl = 'https://aka.ms/vs/17/release/vc_redist.x64.exe';
const redistDest = path.join(process.cwd(), 'src-tauri', 'vc_redist.x64.exe');
// Audit 2026-09-03: sanity floor for the real installer (an error page is
// kilobytes). A pinned SHA-256 would be stronger; the URL is versionless so
// a floor + status check is the stable option.
const MIN_SANE_BYTES = 5 * 1024 * 1024;

// ── CI bundle resources (added 2026-09-05) ──────────────────────────────
// Release-CI root cause: a clean runner has no bin/ or models/ (both
// gitignored, fetched by nothing) so tauri build dies on `..\bin`.
// These MUST stay byte-identical to `src-tauri/src/repair.rs` COMPONENTS
// (same assets-v1 release, same remote asset name, same SHA-256) — the in-app
// repair wizard and CI then resolve the exact same bytes.
//
// 2026-09-15 (ب.١ · ب.٤.أ): `asset` and `dest` are now separate. The release
// asset is named after its license (`ffmpeg-lgpl.exe`) so the LGPL switch is
// auditable, while the file must still LAND as `bin/ffmpeg.exe` because
// `media::resolve_tool("ffmpeg")` looks for exactly that name. The 0.2.4 GPL
// assets keep their old names on the same release, so a published client's
// self-repair keeps verifying the bytes its embedded hash expects.
//
// 2026-09-17 (ن-٢ في خطة 0.2.9 §١١) — **البصمة تُقاس عند الوجود أيضاً**:
// كان الشرط `if (fs.existsSync(dest)) { …; return; }` يفحص **الوجود قبل البصمة**،
// فملف موجود ببصمة خاطئة (تنزيل قديم، أو نصّ أُبدل يدوياً، أو أثر نسخ جزئي) كان
// **يُشحن بلا أي قراءة بصمة** — و`repair.rs` في التطبيق يرفض تلك البايتات نفسها،
// فينكسر الإصلاح الذاتي عند المستخدم بلا أن يسقط شيء في البناء.
// والقاعدة الآن: **موجود ⇒ تُقاس بصمته**، ومخالفتها فشل صريح. والاستثناء الوحيد
// مقصود ومعلَن: `--allow-foreign` لمطوّر يُبقي عمداً أداة أحدث في `bin/`
// (كانت النية القديمة «أدوات المطور الأحدث آمنة»؛ صارت **مُعلَنة** لا صامتة،
// ولا يمرّرها أي مسار إصدار: `pnpm build` و`release.yml` بلا وسائط).
const ASSET_BASE = 'https://github.com/SMSMy/HaramLite/releases/download/assets-v1';
const COMPONENTS = [
    { asset: 'ffmpeg-lgpl.exe', dest: 'ffmpeg.exe', subdir: 'bin', sha256: '799b9ee9484f1cb7eeee997099afc8ab8cda7a2a9bd52615d5ddf3770561dd4b' },
    { asset: 'ffprobe-lgpl.exe', dest: 'ffprobe.exe', subdir: 'bin', sha256: '01af86fa4b71fd53c11862ecbc7089519cdf9fe7403b821ceee860f415b94dab' },
    { asset: 'yt-dlp_win.zip', dest: 'yt-dlp/yt-dlp.exe', subdir: 'bin', sha256: '824860984b96ca01de09f98f7bfd74ed7bbdce72a3340b51af8b9dc5ee037a5f' },
    { asset: 'UVR-MDX-NET-Voc_FT.onnx', dest: 'UVR-MDX-NET-Voc_FT.onnx', subdir: 'models', sha256: '534b2070fcc7df514b13ef660dc8cbb328679c2374d04354a5c42bb14ecce111' },
];
const MIN_COMPONENT_BYTES = 1 * 1024 * 1024;

// ── CLI ─────────────────────────────────────────────────────────────────
const USAGE = `الاستعمال: node ./scripts/fetch_redist.js [خيارات]

  --verify                  تحقّق فقط: كل ملف مطلوب موجود وبصمته مطابقة — **ولا تنزيل**
  --asset-url-base=<url>    أساس روابط الأصول (افتراضاً assets-v1) — للقياس المصنوع
  --allow-foreign           اسمح بملف موجود ببصمة مختلفة (لمطوّر يُبقي أداة أحدث عمداً).
                            لا يمرّرها أي مسار إصدار، ويُطبع تحذير صارخ.
  --help, -h                هذه الرسالة

بلا خيارات (كما في \`pnpm build\` و\`release.yml\`): ينزّل **الغائب** بتحقّق SHA-256،
ويتحقّق من **الموجود** — فملف ببصمة خاطئة يُسقط البناء بصوت عالٍ.`;

function parseArgs(argv) {
    const opts = { verify: false, allowForeign: false, help: false, assetUrlBase: ASSET_BASE };
    for (const raw of argv) {
        if (raw === '--verify') opts.verify = true;
        else if (raw === '--allow-foreign') opts.allowForeign = true;
        else if (raw === '--help' || raw === '-h') opts.help = true;
        else if (raw.startsWith('--asset-url-base=')) opts.assetUrlBase = raw.slice('--asset-url-base='.length).replace(/\/$/, '');
        else fail(`✗ وسيط غير معروف: ${raw}\n\n${USAGE}`);
    }
    if (!opts.assetUrlBase) fail(`✗ --asset-url-base يحتاج قيمة غير فارغة\n\n${USAGE}`);
    return opts;
}

function fail(msg) {
    console.error(msg);
    process.exit(1);
}

function get(targetUrl, redirectsLeft) {
    return new Promise((resolve, reject) => {
        if (redirectsLeft < 0) {
            reject(new Error('Too many redirects'));
            return;
        }
        https.get(targetUrl, { headers: { 'User-Agent': 'HaramLite-CI-fetch/0.2' } }, (response) => {
            const status = response.statusCode ?? 0;
            if (status >= 300 && status < 400 && response.headers.location) {
                response.resume();
                get(response.headers.location, redirectsLeft - 1).then(resolve, reject);
                return;
            }
            if (status !== 200) {
                response.resume();
                reject(new Error(`Unexpected status ${status}`));
                return;
            }
            resolve(response);
        }).on('error', reject);
    });
}

function downloadToFile(url, dest) {
    return get(url, 5).then((response) => new Promise((resolve, reject) => {
        const file = fs.createWriteStream(dest + '.download');
        file.on('error', (err) => reject(new Error(`Write failed: ${err.message}`)));
        response.pipe(file);
        file.on('finish', () => file.close((err) => (err ? reject(err) : resolve())));
    }));
}

function sha256File(filePath) {
    return new Promise((resolve, reject) => {
        const hash = crypto.createHash('sha256');
        const stream = fs.createReadStream(filePath);
        stream.on('error', reject);
        stream.on('data', (chunk) => hash.update(chunk));
        stream.on('end', () => resolve(hash.digest('hex')));
    });
}

/**
 * يقيس **ملفاً موجوداً**: البصمة عند الوجود لا عند التنزيل فقط (ن-٢).
 *
 * يُرجع true إن مضى الملف (مطابق، أو مخالف مع `--allow-foreign`)، ويسقط بـexit 1
 * إن خالف. والملف المخالف **لا يُحذف ولا يُستبدل** هنا: القرار للمستخدم، والحذف
 * الصامت لعمل قد يكون مقصوداً أسوأ من الفشل الصريح.
 */
const MAX_ZIP_ENTRIES = 4096;
const MAX_ENTRY_BYTES = 128 * 1024 * 1024;
const MAX_TOTAL_BYTES = 200 * 1024 * 1024;
const WIN_RESERVED_STEMS = new Set([
    'CON', 'PRN', 'AUX', 'NUL',
    'COM1', 'COM2', 'COM3', 'COM4', 'COM5', 'COM6', 'COM7', 'COM8', 'COM9',
    'LPT1', 'LPT2', 'LPT3', 'LPT4', 'LPT5', 'LPT6', 'LPT7', 'LPT8', 'LPT9',
]);

function hasUnsafeControlOrWinChar(s) {
    for (let i = 0; i < s.length; i += 1) {
        const code = s.charCodeAt(i);
        if (code < 0x20 || '<>"|?*'.includes(s[i])) return true;
    }
    return false;
}

function sanitizeZipEntryPath(name) {
    if (!name || name.startsWith('/') || name.startsWith('\\') || name.includes(':') || hasUnsafeControlOrWinChar(name)) {
        throw new Error(`Unsafe ZIP entry path: ${name}`);
    }
    const isDir = name.endsWith('/') || name.endsWith('\\');
    const segs = [];
    for (const seg of name.split(/[\\/]/)) {
        if (!seg || seg === '.') continue;
        if (seg === '..') throw new Error(`Zip-slip path rejected: ${name}`);
        if (seg.endsWith(' ') || seg.endsWith('.')) throw new Error(`Unsafe trailing dot/space in ZIP entry: ${name}`);
        const stem = seg.replace(/[ .]+$/, '').split('.')[0].replace(/[ .]+$/, '').toUpperCase();
        if (WIN_RESERVED_STEMS.has(stem)) throw new Error(`Windows reserved name rejected in ZIP: ${name}`);
        segs.push(seg);
    }
    return { rel: segs.join(path.sep), normKey: segs.join('/').toLowerCase(), isDir };
}

function extractZipSafely(zipPath, destDir) {
    const buf = fs.readFileSync(zipPath);
    if (buf.length < 22) throw new Error('ZIP archive too small');
    let eocd = -1;
    const minOff = Math.max(0, buf.length - 65557);
    for (let i = buf.length - 22; i >= minOff; i -= 1) {
        if (buf.readUInt32LE(i) === 0x06054b50 && i + 22 + buf.readUInt16LE(i + 20) === buf.length) {
            eocd = i;
            break;
        }
    }
    if (eocd < 0) throw new Error('EOCD not found in ZIP archive');
    const total = buf.readUInt16LE(eocd + 10);
    const cdSize = buf.readUInt32LE(eocd + 12);
    const cdOffset = buf.readUInt32LE(eocd + 16);
    if (total === 0xffff || cdSize === 0xffffffff || cdOffset === 0xffffffff) throw new Error('ZIP64 not supported');
    if (total > MAX_ZIP_ENTRIES) throw new Error(`ZIP entry count (${total}) exceeds cap (${MAX_ZIP_ENTRIES})`);
    if (cdOffset + cdSize > eocd) throw new Error('Invalid Central Directory bounds');
    fs.mkdirSync(destDir, { recursive: true });
    const seenFiles = new Set();
    const seenDirs = new Set();
    const fileAncestors = new Set();
    let totalExtracted = 0;
    let pos = cdOffset;
    for (let idx = 0; idx < total; idx += 1) {
        if (pos + 46 > cdOffset + cdSize || buf.readUInt32LE(pos) !== 0x02014b50) throw new Error('Invalid Central Directory signature');
        const versionMadeBy = buf.readUInt16LE(pos + 4);
        const flags = buf.readUInt16LE(pos + 8);
        const method = buf.readUInt16LE(pos + 10);
        const crc32 = buf.readUInt32LE(pos + 16);
        const compSize = buf.readUInt32LE(pos + 20);
        const uncompSize = buf.readUInt32LE(pos + 24);
        const nameLen = buf.readUInt16LE(pos + 28);
        const extraLen = buf.readUInt16LE(pos + 30);
        const commentLen = buf.readUInt16LE(pos + 32);
        const extAttrs = buf.readUInt32LE(pos + 38);
        const lfhOff = buf.readUInt32LE(pos + 42);
        const recEnd = pos + 46 + nameLen + extraLen + commentLen;
        if (recEnd > cdOffset + cdSize) throw new Error('Truncated Central Directory entry');
        const name = buf.subarray(pos + 46, pos + 46 + nameLen).toString('utf8');
        pos = recEnd;
        if ((flags & 1) !== 0) throw new Error(`Encrypted ZIP entry rejected: ${name}`);
        const posixType = (extAttrs >>> 16) & 0o170000;
        if (posixType === 0o120000) throw new Error(`Symlink ZIP entry rejected: ${name}`);
        if ((versionMadeBy >> 8) === 3 && posixType !== 0 && posixType !== 0o100000 && posixType !== 0o040000) {
            throw new Error(`Special POSIX ZIP entry rejected: ${name}`);
        }
        if (uncompSize > MAX_ENTRY_BYTES) throw new Error(`ZIP entry exceeds size cap: ${name}`);
        const { rel, normKey, isDir } = sanitizeZipEntryPath(name);
        if (!rel) continue;
        if (isDir) {
            if (seenFiles.has(normKey)) throw new Error(`Duplicate/colliding ZIP path rejected: ${name}`);
            seenDirs.add(normKey);
            fs.mkdirSync(path.join(destDir, rel), { recursive: true });
            continue;
        }
        if (seenFiles.has(normKey) || seenDirs.has(normKey) || fileAncestors.has(normKey)) {
            throw new Error(`Duplicate/colliding ZIP path rejected: ${name}`);
        }
        const parts = normKey.split('/');
        for (let k = 1; k < parts.length; k += 1) {
            const anc = parts.slice(0, k).join('/');
            if (seenFiles.has(anc)) throw new Error(`Duplicate/colliding ZIP ancestor rejected: ${name}`);
            fileAncestors.add(anc);
        }
        seenFiles.add(normKey);
        if (lfhOff + 30 > cdOffset || buf.readUInt32LE(lfhOff) !== 0x04034b50) throw new Error(`Invalid LFH for ${name}`);
        if (buf.readUInt16LE(lfhOff + 8) !== method) throw new Error(`LFH compression method mismatch for ${name}`);
        const lfhNameLen = buf.readUInt16LE(lfhOff + 26);
        const lfhExtraLen = buf.readUInt16LE(lfhOff + 28);
        const dataStart = lfhOff + 30 + lfhNameLen + lfhExtraLen;
        if (dataStart + compSize > cdOffset) throw new Error(`Compressed data out of bounds for ${name}`);
        const slice = buf.subarray(dataStart, dataStart + compSize);
        let data;
        if (method === 0) {
            if (compSize !== uncompSize) throw new Error(`Stored entry size mismatch for ${name}`);
            data = slice;
        } else if (method === 8) {
            data = zlib.inflateRawSync(slice, { maxOutputLength: MAX_ENTRY_BYTES });
        } else {
            throw new Error(`Unsupported ZIP compression method ${method} for ${name}`);
        }
        totalExtracted += data.length;
        if (totalExtracted > MAX_TOTAL_BYTES) throw new Error(`ZIP total extracted size exceeds ${MAX_TOTAL_BYTES} bytes`);
        if (data.length !== uncompSize) throw new Error(`Size mismatch extracting ${name}`);
        if ((zlib.crc32(data) >>> 0) !== crc32) throw new Error(`CRC-32 mismatch extracting ${name}`);
        const outPath = path.join(destDir, rel);
        fs.mkdirSync(path.dirname(outPath), { recursive: true });
        fs.writeFileSync(outPath, data, { flag: 'wx' });
    }
    const leafExe = path.join(destDir, 'yt-dlp.exe');
    if (!fs.existsSync(leafExe)) {
        const items = fs.readdirSync(destDir);
        if (items.length === 1) {
            const sub = path.join(destDir, items[0]);
            if (fs.statSync(sub).isDirectory() && fs.existsSync(path.join(sub, 'yt-dlp.exe'))) {
                for (const child of fs.readdirSync(sub)) {
                    fs.renameSync(path.join(sub, child), path.join(destDir, child));
                }
                fs.rmdirSync(sub);
            }
        }
    }
    if (!fs.existsSync(leafExe)) throw new Error('yt-dlp.exe missing after ZIP extraction');
}

function legacyOnefilePath(comp) {
    if (!comp.asset.endsWith('.zip') || !comp.dest.includes('/')) return null;
    return path.join(process.cwd(), comp.subdir, path.basename(comp.dest));
}

function enforceOrCleanLegacyOnefile(comp, opts) {
    const legacy = legacyOnefilePath(comp);
    if (!legacy || !fs.existsSync(legacy)) return;
    if (opts.verify) {
        fail(
            `✗ عُثر على الملف القديم ${legacy} بجانب حزمة ${comp.dest} — احذفه حتى لا يشحن المثبّت النسختين معاً (+23 MB).`
        );
    }
    fs.unlinkSync(legacy);
    console.log(`Removed stale legacy onefile binary: ${legacy}`);
}

async function verifyExisting(dest, comp, opts) {
    if (comp.asset.endsWith('.zip')) {
        enforceOrCleanLegacyOnefile(comp, opts);
        const installDir = path.dirname(dest);
        const stampPath = path.join(installDir, '.source.sha256');
        const actual = fs.existsSync(stampPath) ? fs.readFileSync(stampPath, 'utf8').trim() : '(missing .source.sha256)';
        const hasInternal = fs.existsSync(path.join(installDir, '_internal'));
        if (actual === comp.sha256 && hasInternal) {
            console.log(`${comp.dest} already exists and matches its pinned archive SHA-256 — skipping download.`);
            return true;
        }
        if (opts.allowForeign) {
            console.warn(
                `⚠ ${comp.dest} موجود ببصمة مختلفة — مُرِّر بـ--allow-foreign (لمطوّر يُبقي أداة أحدث عمداً).\n` +
                `    المقروء:  ${actual}\n    المثبَّت: ${comp.sha256}`
            );
            return true;
        }
        fail(
            `✗ ${comp.dest} موجود لكن بصمته لا تطابق المثبَّتة — لا تُشحن بايتات أجنبية.\n` +
            `    الملف:    ${dest}\n` +
            `    المقروء:  ${actual}\n` +
            `    المثبَّت: ${comp.sha256}`
        );
        return false;
    }
    const size = fs.statSync(dest).size;
    const actual = await sha256File(dest);
    if (actual === comp.sha256) {
        console.log(`${comp.dest} already exists and matches its pinned SHA-256 (${size} bytes) — skipping download.`);
        return true;
    }
    if (opts.allowForeign) {
        console.warn(
            `⚠ ${comp.dest} موجود ببصمة مختلفة — مُرِّر بـ--allow-foreign (لمطوّر يُبقي أداة أحدث عمداً).\n` +
            `    المقروء:  ${actual}\n    المثبَّت: ${comp.sha256}`
        );
        return true;
    }
    fail(
        `✗ ${comp.dest} موجود لكن بصمته لا تطابق المثبَّتة — لا تُشحن بايتات أجنبية.\n` +
        `    الملف:    ${dest} (${size} bytes)\n` +
        `    المقروء:  ${actual}\n` +
        `    المثبَّت: ${comp.sha256}\n` +
        `    وrepair.rs في التطبيق يرفض هذه البايتات نفسها ⇒ الإصلاح الذاتي مكسور بصمت.\n` +
        `    للإصلاح: احذف الملف وأعد التشغيل، أو node scripts/fetch-resources.cjs --force --only=${comp.dest}\n` +
        `    (ولمطوّر يُبقي أداة أحدث عمداً: --allow-foreign — ولا يمرّرها أي مسار إصدار)`
    );
    return false; // unreachable: fail() يخرج
}

async function fetchComponent(comp, opts) {
    const dest = path.join(process.cwd(), comp.subdir, comp.dest);
    if (fs.existsSync(dest)) {
        await verifyExisting(dest, comp, opts);
        return;
    }
    if (opts.verify) {
        fail(`✗ ${comp.dest} مفقود — و--verify لا ينزّل شيئاً (والمطلوب قبل البناء: sha256 ${comp.sha256})`);
    }
    const isZip = comp.asset.endsWith('.zip');
    const dlTarget = isZip
        ? path.join(process.cwd(), comp.subdir, comp.asset)
        : dest;
    fs.mkdirSync(path.dirname(dlTarget), { recursive: true });
    const url = `${opts.assetUrlBase}/${comp.asset}`;
    console.log(`Downloading ${comp.asset} (~large, one-time on clean runners)...`);
    try {
        await downloadToFile(url, dlTarget);
        const tmp = dlTarget + '.download';
        const size = fs.statSync(tmp).size;
        if (size < MIN_COMPONENT_BYTES) {
            fs.unlinkSync(tmp);
            fail(`✗ ${comp.asset} too small (${size} bytes) — refusing it`);
        }
        const actual = await sha256File(tmp);
        if (actual !== comp.sha256) {
            fs.unlinkSync(tmp);
            fail(`✗ ${comp.asset} SHA-256 mismatch:\n  got      ${actual}\n  expected ${comp.sha256}`);
        }
        if (isZip) {
            const installDir = path.dirname(dest);
            const stagingDir = installDir + `.staging-${process.pid}`;
            fs.rmSync(stagingDir, { recursive: true, force: true });
            extractZipSafely(tmp, stagingDir);
            fs.writeFileSync(path.join(stagingDir, '.source.sha256'), comp.sha256);
            fs.rmSync(installDir, { recursive: true, force: true });
            fs.renameSync(stagingDir, installDir);
            fs.unlinkSync(tmp);
            enforceOrCleanLegacyOnefile(comp, opts);
            console.log(`${comp.asset} verified & extracted (${size} bytes, sha256 ok) → ${comp.dest}`);
        } else {
            fs.renameSync(tmp, dest);
            console.log(`${comp.asset} verified (${size} bytes, sha256 ok) → ${comp.dest}`);
        }
    } catch (err) {
        try { fs.unlinkSync(dlTarget + '.download'); } catch { /* already gone */ }
        fail(`✗ Failed fetching ${comp.asset}: ${err.message}`);
    }
}

/**
 * `vc_redist.x64.exe`: لا بصمة مثبَّتة له (الرابط بلا إصدار — انظر الأرضية أعلاه)،
 * فالمقيس **عند الوجود** أرضية الحجم: ملف 0 بايت أو صفحة خطأ محفوظة كانت تمرّ
 * بصمت قبل هذا (ن-٢ في شقّه الثاني).
 */
async function checkRedist(opts) {
    if (fs.existsSync(redistDest)) {
        const size = fs.statSync(redistDest).size;
        if (size < MIN_SANE_BYTES) {
            fail(
                `✗ vc_redist.x64.exe موجود لكن حجمه ${size} bytes — أصغر من الأرضية ${MIN_SANE_BYTES}.\n` +
                `    الملف: ${redistDest} (صفحة خطأ أو تنزيل منقطع محفوظ؟) — ارفض شحنه.\n` +
                `    للإصلاح: احذف الملف وأعد التشغيل.`
            );
        }
        console.log(`vc_redist.x64.exe already exists (${size} bytes ≥ floor), skipping download.`);
        return;
    }
    if (opts.verify) {
        fail(`✗ vc_redist.x64.exe مفقود — و--verify لا ينزّل شيئاً (وهو مورد حزمة مطلوب)`);
    }
    console.log('Downloading vc_redist.x64.exe...');
    await new Promise((resolve) => downloadRedist(redistUrl, 3, resolve));
}

// Legacy callback downloader for vc_redist (behavior preserved).
function downloadRedist(targetUrl, redirectsLeft, onDone) {
    if (redirectsLeft < 0) fail('✗ Too many redirects fetching vc_redist.x64.exe');
    https.get(targetUrl, function(response) {
        const status = response.statusCode ?? 0;
        if (status >= 300 && status < 400 && response.headers.location) {
            response.resume();
            downloadRedist(response.headers.location, redirectsLeft - 1, onDone);
            return;
        }
        if (status !== 200) {
            response.resume();
            fail(`✗ Unexpected status ${status} fetching vc_redist.x64.exe — refusing to bundle it`);
            return;
        }
        const file = fs.createWriteStream(redistDest);
        file.on('error', (err) => fail(`✗ Write failed for vc_redist.x64.exe: ${err.message}`));
        response.pipe(file);
        file.on('finish', () => {
            file.close(() => {
                let size = 0;
                try { size = fs.statSync(redistDest).size; } catch { /* handled below */ }
                if (size < MIN_SANE_BYTES) {
                    fail(`✗ vc_redist.x64.exe too small (${size} bytes) — refusing to bundle it`);
                    return;
                }
                console.log(`Download complete (${size} bytes).`);
                onDone();
            });
        });
    }).on('error', function(err) {
        fail(`✗ Error downloading vc_redist.x64.exe: ${err.message}`);
    });
}

async function main() {
    const opts = parseArgs(process.argv.slice(2));
    if (opts.help) {
        console.log(USAGE);
        return;
    }
    if (opts.verify) console.log('الوضع: تحقّق فقط (--verify) — لا تنزيل ولا كتابة.');
    await checkRedist(opts);
    for (const comp of COMPONENTS) {
        await fetchComponent(comp, opts);
    }
    if (opts.verify) {
        console.log(`✓ --verify: ${COMPONENTS.length} مكوّناً + vc_redist.x64.exe موجودة وبصماتها مطابقة.`);
    }
}

main().catch((err) => fail(`✗ ${String(err && err.message ? err.message : err)}`));

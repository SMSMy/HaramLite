/* مزامنة شارة الإصدار وروابط التنزيل مع أحدث نشرة مستقرة (SemVer) — مصدر واحد
   للصفحة الرئيسية وأدلة الاستخدام الـ14. القيمة المكتوبة في HTML تبقى احتياطاً عند
   انقطاع الشبكة أو تعطيل JS. */
(function () {
  var API_URL = 'https://api.github.com/repos/SMSMy/HaramLite/releases/latest';
  var ALLOWED_DOWNLOAD_PREFIX = 'https://github.com/SMSMy/HaramLite/releases/download/';
  var CACHE_KEY = 'hl.release';
  var TTL_MS = 10 * 60 * 1000;

  function isTrustedDownloadUrl(url) {
    if (typeof url !== 'string' || !url) return false;
    if (/%\s*2\s*e/i.test(url) || /[\s\u0000-\u001f]/.test(url)) return false;
    if (url.indexOf(ALLOWED_DOWNLOAD_PREFIX) !== 0) return false;
    try {
      var u = new URL(url);
      if (u.protocol !== 'https:' || u.hostname !== 'github.com') return false;
      if (u.pathname.indexOf('/SMSMy/HaramLite/releases/download/') !== 0) return false;
      if (/(?:^|\/)\.\.(?:\/|$)/.test(u.pathname)) return false;
      return true;
    } catch (e) {
      return false;
    }
  }

  function applyRelease(data) {
    if (!data || typeof data !== 'object' || !data.tag_name) return false;
    var tag = String(data.tag_name);
    /* لا نثق بوسم لا يشبه رقماً دلالياً (مثل قناة assets-v1 أو أي وسم غير SemVer). */
    if (!/^v?\d+\.\d+\.\d+$/.test(String(tag))) return;
    var raw = tag.replace(/^v/i, '');

    if (window.HaramLiteState && typeof window.HaramLiteState.setVersion === 'function') {
      window.HaramLiteState.setVersion(tag);
      if (window.HaramLiteState.releases) window.HaramLiteState.releases.tag = tag;
    }
    if (typeof document !== 'undefined' && document.title) {
      document.title = document.title.replace(/\d+\.\d+\.\d+/, raw);
    }
    document.querySelectorAll('.js-release-tag').forEach(function (el) { el.textContent = tag; });
    document.querySelectorAll('.js-version-text').forEach(function (el) { el.textContent = raw; });
    /* رابط ملف البصمات يُبنى من الوسم نفسه لا من latest. */
    var sumsUrl = ALLOWED_DOWNLOAD_PREFIX + tag + '/SHA256SUMS.txt';
    document.querySelectorAll('.js-sums-link').forEach(function (el) { el.href = sumsUrl; });
    document.querySelectorAll('[data-i18n-alt-v]').forEach(function (el) {
      var alt = el.getAttribute('data-i18n-alt-v');
      if (alt) el.setAttribute('data-i18n-alt-v', alt.replace(/\{v\}/g, raw));
    });

    var assets = Array.isArray(data.assets) ? data.assets : [];
    var exeAsset = assets.find(function (a) { return a && typeof a.name === 'string' && a.name.endsWith('-setup.exe'); }) || null;
    var msiAsset = assets.find(function (a) { return a && typeof a.name === 'string' && a.name.endsWith('.msi'); }) || null;

    if (exeAsset) {
      if (isTrustedDownloadUrl(exeAsset.browser_download_url)) {
        if (window.HaramLiteState && window.HaramLiteState.releases) {
          window.HaramLiteState.releases.exeUrl = exeAsset.browser_download_url;
        }
        document.querySelectorAll('.js-exe-link').forEach(function (el) {
          el.href = exeAsset.browser_download_url;
        });
      }
      var exeMB = (exeAsset.size / (1024 * 1024)).toFixed(1) + ' MB';
      document.querySelectorAll('.js-exe-name').forEach(function (el) { el.textContent = exeAsset.name; });
      document.querySelectorAll('.js-exe-size').forEach(function (el) { el.textContent = exeMB; });
      var exeSha = String(exeAsset.digest || '').replace(/^sha256:/i, '');
      if (/^[0-9a-f]{64}$/i.test(exeSha)) {
        document.querySelectorAll('.js-exe-sha').forEach(function (el) { el.textContent = exeSha; });
      }
      document.querySelectorAll('.js-exe-text').forEach(function (el) {
        el.textContent = (el.textContent || '').replace(/\d+(\.\d+)*/, raw);
      });
    }

    if (msiAsset) {
      if (isTrustedDownloadUrl(msiAsset.browser_download_url)) {
        if (window.HaramLiteState && window.HaramLiteState.releases) {
          window.HaramLiteState.releases.msiUrl = msiAsset.browser_download_url;
        }
        document.querySelectorAll('.js-msi-link').forEach(function (el) {
          el.href = msiAsset.browser_download_url;
        });
      }
      document.querySelectorAll('.js-msi-name').forEach(function (el) { el.textContent = msiAsset.name; });
      document.querySelectorAll('.js-msi-size').forEach(function (el) {
        el.textContent = (msiAsset.size / (1024 * 1024)).toFixed(1) + ' MB';
      });
      var msiSha = String(msiAsset.digest || '').replace(/^sha256:/i, '');
      if (/^[0-9a-f]{64}$/i.test(msiSha)) {
        document.querySelectorAll('.js-msi-sha').forEach(function (el) { el.textContent = msiSha; });
      }
    }
    return true;
  }

  function fetchLatestRelease() {
    try {
      var data = null;
      try {
        var cached = sessionStorage.getItem(CACHE_KEY);
        if (cached) {
          var parsed = JSON.parse(cached);
          if (parsed && parsed.savedAt && (Date.now() - parsed.savedAt) < TTL_MS && parsed.data) {
            data = parsed.data;
          }
        }
      } catch (e) {}
      if (data) {
        return Promise.resolve(applyRelease(data));
      }
      return fetch(API_URL)
        .then(function (res) { return res && res.ok ? res.json() : null; })
        .then(function (d) {
          if (!d) return false;
          var applied = applyRelease(d);
          if (applied) {
            try { sessionStorage.setItem(CACHE_KEY, JSON.stringify({ savedAt: Date.now(), data: d })); } catch (e) {}
          }
          return applied;
        })
        .catch(function () { return false; });
    } catch (e) {
      return Promise.resolve(false);
    }
  }

  window.HaramLiteReleaseSync = {
    fetchLatestRelease: fetchLatestRelease,
    applyRelease: applyRelease,
    isTrustedDownloadUrl: isTrustedDownloadUrl,
    ALLOWED_DOWNLOAD_PREFIX: ALLOWED_DOWNLOAD_PREFIX,
  };
  if (window.HaramLiteState) {
    window.HaramLiteState.fetchLatestRelease = fetchLatestRelease;
  }
  document.addEventListener('DOMContentLoaded', function () {
    fetchLatestRelease();
  });
})();

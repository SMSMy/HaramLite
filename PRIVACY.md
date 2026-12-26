# Privacy Policy — HaramLite Bridge (browser extension)

**Last updated: 2026-12-26**

HaramLite Bridge is a companion extension for the **HaramLite** desktop application, which the user installs and
runs on their own computer. The extension exists for one purpose: to hand a video link the user explicitly chose
to that local application, and to show the processing controls on the page being watched.

## What the extension does NOT do

- It does **not** collect, store, or transmit any personal data.
- It does **not** send anything to the developer or to any third party.
- It contains **no analytics, no advertising, no tracking, and no remote code**. All of its code ships inside the
  package; it never downloads or evaluates code from a server.
- It does **not** read your browsing history, and it does not read any tab you have not acted on.

## What it handles, and where it stays

| Item | Where it goes |
|---|---|
| Two user preferences — the preferred processing mode (Song / Clip) and the interface language (Arabic / English) | Stored locally in `chrome.storage.local` on the user's own device, so the last choice persists. Never transmitted anywhere. |
| The same processing-mode preference, kept in one further place | The chosen processing mode is **also** written to YouTube's own `localStorage` on the same device, so a choice made in an earlier version of the extension still works. Nothing is transmitted anywhere. |
| The URL of the page/link the user explicitly chose to process, plus the selected mode | Sent over the **local Native Messaging channel** to the HaramLite application installed on the same machine. |
| Short status messages (for example: "link received", "processing started") | Exchanged with that same local application, so the page can show progress. |

Everything the desktop application produces — downloaded media, separated audio, and its settings — is written to
the user's own folders on the user's own machine. No part of that data reaches the developer.

## Permissions and why they are requested

- **`nativeMessaging`** — the only channel to the locally installed HaramLite application. There is no remote server.
- **`storage`** — to keep the two local preferences above.
- **`contextMenus`** — to add the right-click entries ("Send link", "Send page", "Send video", "Song mode", "Clip mode").
- **`activeTab`** — to read the current tab's URL only at the moment the user clicks the extension.
- **Content script match pattern `https://*.youtube.com/*`** — the content script runs **only** over HTTPS on YouTube and YouTube Music, to place
  the processing controls in the player bar and to play back audio that the user's own machine produced locally.
  It is inactive on every other site. This pattern is declared under `content_scripts`, not under `host_permissions`:
  **the manifest declares no `host_permissions` at all**, so the extension holds no standing host access beyond that
  content-script scope.

## The desktop application, and Telegram

This policy covers the browser extension. The HaramLite desktop application has its own policy,
served at `haramlite.com/PRIVACY.html`. In one sentence, for the one feature that reaches beyond
this device: if you enable the application's **optional Telegram bot**, the messages you send it
travel through **Telegram's servers** like any chat — Telegram is a third party for that feature —
and the bot's replies and results come back through the same channel. If you choose the optional
one-click QR setup (`tg.haramlite.com`), Cloudflare Workers/D1 acts as a short-lived broker to
provision and rotate the managed bot token (whereas entering a `@BotFather` token manually uses
no broker at all). The processing itself still happens on your machine. The desktop app also performs 24-hour startup checks against GitHub (`latest.json` signed with `minisign` for app updates, and `yt-dlp` releases, which can be turned off in Settings → Tools & Help). The application policy
carries the full disclosure (what is stored, the DPAPI-sealed bot token, `telegram_rotate_token`, and `api_hash`, logs, and broker trust
boundaries); this pointer exists so the extension policy is never read as "nothing ever leaves the
device, no exceptions" without it.

## Children

The extension is not directed at children and collects no data from anyone.

## Changes

Any change to this policy will appear as a new revision of this file in the project's public repository.

## Contact

Questions or reports: open an issue in the project repository — https://github.com/SMSMy/HaramLite/issues

---

## بالعربية (خلاصة)

إضافة **HaramLite Bridge** مرافق لتطبيق **HaramLite** الذي يُثبّته المستخدم ويعمل على جهازه. **لا تجمع الإضافة أي
بيانات ولا ترسل شيئاً إلى المطوّر أو إلى أي طرف ثالث**، ولا تحتوي على تحليلات أو إعلانات أو تتبّع أو شيفرة عن بُعد.
ولا تقرأ سجلّ التصفّح ولا أي تبويب لم يتفاعل معه المستخدم.

ما تتعامل معه: **تفضيلان محليان** (وضع المعالجة Song/Clip ولغة الواجهة) يُحفظان في `chrome.storage.local` على جهاز
المستخدم، **والرابط الذي اختاره صراحةً مع الوضع المختار** يُمرَّران عبر **قناة Native Messaging المحلية** إلى تطبيق
HaramLite على الجهاز نفسه، ومعهما **رسائل حالة قصيرة**. وكل ما ينتجه التطبيق (الوسائط والملفات وإعداداته) يُكتب في
مجلدات المستخدم على جهازه. وسكربت الصفحة يعمل **على يوتيوب ويوتيوب ميوزيك وحدهما** لوضع أزرار المعالجة وتشغيل
الصوت المُنتَج محلياً، ولا يعمل على أي موقع آخر. **وتيليجرام**: تفعيل بوت تيليجرام في التطبيق المكتبي (اختياري)
يجعل رسائلك تمرّ عبر خوادم تيليجرام كأي محادثة — تيليجرام طرف ثالث لهذه الميزة وحدها، وعند اختيار
الربط التلقائي بالباركود (`tg.haramlite.com`) يعمل وسيط Cloudflare Workers/D1 على إنشاء البوت وتدوير
توكنه (بينما يبقى إدخال توكن `@BotFather` يدوياً بلا أي وسيط)، والمعالجة نفسها تبقى على
جهازك — والإفصاح الكامل وحدود الثقة في سياسة التطبيق: `haramlite.com/PRIVACY.html`.

/* ── شاشة الإعدادات **داخل نافذة التطبيق** ────────────────────────────────
 * قرار المالك (2026-09-23): «القائمة المنسدلة أصبحت طويلة» ⇒ شاشة كاملة.
 * وقراره النهائي (2026-09-24): **إلغاء النافذة المستقلة** — لأنها صارت **نافذة
 * العملية الرئيسية** (`MainWindowTitle = "HaramLite — الإعدادات"`)، وبيضاء،
 * و**بقيت عالقة بعد إغلاق التطبيق** حتى أُنهيت عملياته يدوياً (`HaramLite = 0`).
 * فالمسار الثاني أضاف صنف عطب كاملاً (إقلاع ثانٍ · هوية نافذة · عمرٌ لا يتبع عمر
 * التطبيق) مقابل مكسب صفر ⇒ فالإعدادات **شاشة داخل النافذة الواحدة**.
 *
 * **والوضع من حالة داخلية** (`screenOn` أدناه + زرّان)، **ولا يُقرأ لابل نافذة
 * إطلاقاً** — و`location.hash` باقٍ **بديلاً للاختبار فقط** (‏`wireSettingsScreen`).
 *
 * **ومصدر حالة واحد**: الشاشة **هي** العناصر نفسها (`#setting-*` · `#max-jobs` ·
 * `#tg-*`…) التي تربطها `settingsPanel.ts`؛ فليس هنا نسخة ثانية من أي قيمة ولا من
 * أي نداء — التبديل يُظهر/يُخفي، والكتابة تمرّ من `pushSettings()` القائم،
 * والواجهة تتحدّث بحدث `settings-changed` القائم.
 *
 * **والحالة محفوظة ما دام التطبيق يعمل**: لا إخفاء لنافذة ولا تدمير — الشاشة
 * تُبدَّل داخل نفس الـDOM، والتبويب المختار (`currentTab`) يُحفظ ويُعاد عند
 * العودة، وقيمةٌ في حقل لم تُحفظ تبقى في مكانها.
 */

/** تبويبات الشاشة — **الترتيب هو ترتيب الأزرار والحاويات** (تُطابَق بالاسم).
 *
 * **و`engine` لم يعد منها** (جولة settings2 الرابعة): كان يحمل `#cuda-provider`
 * و`#max-jobs` (نُقلا إلى `performance`)، ثم `#keep-inst` و`#fmt-select` (أُعيدا
 * إلى اللوحة المتقدّمة خلف ٦ نقرات بقرار المالك) ⇒ **صار بلا أي معرّف**، وتبويبٌ
 * فارغ عطبٌ لا تبسيط. فحُذف التبويب (زرّه وحاويته وتسميته) بدل تركه فارغاً.
 * **وحارسه**: «لا تبويب بلا معرّف» في `src/__tests__/settingsTabs.test.ts`. */
import { trapFocus } from './util';

export const SETTINGS_TABS = [
  'performance',
  'watch',
  'bridge',
  'telegram',
  'update',
  'about',
] as const;

export type SettingsTab = (typeof SETTINGS_TABS)[number];

/** الوضع الداخلي — **المصدر الوحيد** لحال «أنا في الإعدادات». */
let screenOn = false;
let settingsRelease: (() => void) | null = null;

/** التبويب المختار — **محفوظ** ليعود كما كان عند إعادة الدخول. */
let currentTab: SettingsTab = 'performance';

/** هل نحن في شاشة الإعدادات الآن؟ (يُقاس في الاختبار) */
export function settingsScreenIsOn(): boolean {
  return screenOn;
}

/** التبويب المختار الآن (يُقاس في الاختبار) */
export function settingsScreenTab(): SettingsTab {
  return currentTab;
}

/** يُظهر تبويباً ويُخفي البقية، ويُعلن الحالة على الأزرار (`aria-selected`). */
export function showTab(doc: Document, tab: SettingsTab): void {
  currentTab = tab;
  for (const panel of Array.from(doc.querySelectorAll<HTMLElement>('.settings-tab-panel'))) {
    panel.hidden = panel.dataset.tab !== tab;
  }
  for (const btn of Array.from(doc.querySelectorAll<HTMLElement>('[data-tab-btn]'))) {
    btn.setAttribute('aria-selected', btn.dataset.tabBtn === tab ? 'true' : 'false');
  }
}

/**
 * يضبط الوضع: داخل الشاشة **تظهر الشاشة**، ويُخفى `<main>` بـ`settings-mode`؛
 * وخارجها العكس.
 *
 * **وضمانة «لا شاشة فارغة»**: لا يُضاف `settings-mode` (الذي يُخفي `<main>`) إلا
 * إذا كانت الشاشة **ظاهرة فعلاً** — وإلا بقي العرض الرئيسي كما هو، فلا تبقى
 * النافذة بلا مرئيّ (وهو صنف العطب الذي أُبلغ عنه ميدانياً).
 */
export function applySettingsMode(doc: Document, on: boolean): void {
  const body = doc.body;
  const screen = doc.getElementById('settings-menu');
  if (!screen) return;
  doc.getElementById('btn-settings')?.setAttribute('aria-expanded', on ? 'true' : 'false');
  if (on) {
    screen.classList.remove('hidden');
    if (screen.classList.contains('hidden')) {
      // الحاوية غير قابلة للإظهار ⇒ لا نُخفِي المحتوى الرئيسي بلا بديل.
      screenOn = false;
      body.classList.remove('settings-mode');
      return;
    }
    screenOn = true;
    body.classList.add('settings-mode');
    screen.setAttribute('aria-modal', 'true');
    showTab(doc, currentTab); // **يُعاد التبويب المحفوظ** لا الأوّل دائماً
    settingsRelease?.();
    settingsRelease = trapFocus(screen);
  } else {
    screenOn = false;
    settingsRelease?.();
    settingsRelease = null;
    body.classList.remove('settings-mode');
    screen.classList.add('hidden');
    screen.setAttribute('aria-modal', 'false');
  }
}

/** يفتح شاشة الإعدادات داخل النافذة (نداء زرّ الإعدادات). */
export function openSettingsScreen(doc: Document = document): void {
  applySettingsMode(doc, true);
}

/** زرّ الرجوع/الإغلاق في الشاشة: يعيد العرض الرئيسي — **بلا إخفاء ولا تدمير**. */
export function closeSettingsScreen(doc: Document = document): void {
  applySettingsMode(doc, false);
}

/** يربط أزرار التبويبات وزرّ الرجوع. */
export function wireTabButtons(doc: Document): void {
  const tabs = Array.from(doc.querySelectorAll<HTMLElement>('[data-tab-btn]'));
  const selectTab = (btn: HTMLElement | undefined): void => {
    if (!btn) return;
    const name = btn.dataset.tabBtn;
    if (name && (SETTINGS_TABS as readonly string[]).includes(name)) {
      showTab(doc, name as SettingsTab);
      btn.focus();
    }
  };
  for (const btn of tabs) {
    btn.addEventListener('click', () => {
      const name = btn.dataset.tabBtn;
      if (name && (SETTINGS_TABS as readonly string[]).includes(name)) {
        showTab(doc, name as SettingsTab);
      }
    });
  }
  doc.getElementById('settings-tabs')?.addEventListener('keydown', (ev) => {
    const kev = ev as KeyboardEvent;
    const active = doc.activeElement as HTMLElement | null;
    const idx = tabs.findIndex((b) => b === active);
    if (idx < 0) return;
    if (kev.key === 'ArrowDown') {
      kev.preventDefault();
      selectTab(tabs[(idx + 1) % tabs.length]);
    } else if (kev.key === 'ArrowUp') {
      kev.preventDefault();
      selectTab(tabs[(idx - 1 + tabs.length) % tabs.length]);
    } else if (kev.key === 'Home') {
      kev.preventDefault();
      selectTab(tabs[0]);
    } else if (kev.key === 'End') {
      kev.preventDefault();
      selectTab(tabs[tabs.length - 1]);
    }
  });
  doc.getElementById('settings-close')?.addEventListener('click', () => {
    closeSettingsScreen(doc);
  });
  doc.addEventListener('keydown', (ev) => {
    if (ev.key !== 'Escape' || !screenOn) return;
    const blocked = ['tg-overlay', 'pl-overlay', 'repair-overlay'].some((id) => {
      const ov = doc.getElementById(id);
      return !!ov && !ov.classList.contains('hidden');
    });
    if (!blocked) closeSettingsScreen(doc);
  });
}

/**
 * يُنادى مرّة عند الإقلاع: يضبط الوضع الأوّلي ويربط التبويبات وزرّ الرجوع.
 *
 * **والوضع الأوّلي من `location.hash` وحده** — بديلٌ **للاختبار** (`#settings`)،
 * **ولا قراءة لابل نافذة إطلاقاً**. وفي التطبيق الحقيقي يبدأ الوضع **مطفأً**
 * ويُفتح بالزرّ.
 */
export function wireSettingsScreen(doc: Document = document): void {
  const want = (doc.defaultView?.location.hash ?? '').replace(/^#/, '') === 'settings';
  applySettingsMode(doc, want);
  wireTabButtons(doc);
}

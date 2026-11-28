/* ── إ1 (م1) · حزمة فايرفوكس تحوّل service_worker إلى background.scripts ─────
 * العطل المقيس حيّاً (Firefox 158.0): حزمة `pack:ext:firefox` كانت تُبقي
 * `background.service_worker` فتُرفض الحزمة عند التحميل (`Error: background.service_worker
 * is currently disabled. Add background.scripts.`).
 *
 * الدالة النقية `manifestForTarget` في `scripts/pack-extension.js` تحوّل الهدف
 * `'firefox'` إلى `background.scripts` وتُبقي هدف `'chrome'` على `service_worker`.
 */
import { describe, expect, it } from 'vitest';
import PACK_JS from '../../scripts/pack-extension.js?raw';
import SOURCE_MANIFEST_RAW from '../../browser-extension/manifest.json?raw';

function extractFn(src: string, sig: string): string {
  const start = src.indexOf(sig);
  if (start < 0) throw new Error(`missing ${sig}`);
  const open = src.indexOf('{', start);
  let depth = 0;
  for (let i = open; i < src.length; i++) {
    if (src[i] === '{') depth++;
    else if (src[i] === '}') {
      depth--;
      if (depth === 0) return src.slice(start, i + 1);
    }
  }
  throw new Error(`unclosed ${sig}`);
}

type ManifestShape = {
  manifest_version: number;
  version: string;
  key?: string;
  browser_specific_settings?: { gecko?: { id?: string } };
  background?: { service_worker?: string; scripts?: string[] };
  web_accessible_resources?: Array<string | { resources: string[]; matches: string[] }>;
};

const manifestForTarget = new Function(
  `${extractFn(PACK_JS, 'function manifestForTarget(')} return manifestForTarget;`,
)() as (raw: ManifestShape, target: string) => ManifestShape;

const SOURCE_MANIFEST = JSON.parse(SOURCE_MANIFEST_RAW) as ManifestShape;

function assertFirefoxContract(mf: ManifestShape) {
  expect(mf.key).toBeUndefined();
  expect(mf.browser_specific_settings?.gecko?.id).toBe('haramlite_bridge@harammute.app');
  expect(mf.background).toEqual({ scripts: ['background.js'] });
  expect(mf.background?.service_worker).toBeUndefined();
  expect(Array.isArray(mf.web_accessible_resources)).toBe(true);
  expect(typeof mf.web_accessible_resources?.[0]).toBe('object');
  expect(mf.web_accessible_resources?.[0]).toEqual({
    resources: ['icon128.png'],
    matches: ['*://*.youtube.com/*'],
  });
}

describe('إ1 · pack-extension manifestForTarget', () => {
  it('هدف firefox: يحوّل background.service_worker إلى scripts ويُبقي web_accessible_resources بصيغة MV3 كائن', () => {
    const ff = manifestForTarget(SOURCE_MANIFEST, 'firefox');
    assertFirefoxContract(ff);
  });

  it('هدف chrome: يُبقي background.service_worker ويجرّد key وbrowser_specific_settings', () => {
    const ch = manifestForTarget(SOURCE_MANIFEST, 'chrome');
    expect(ch.key).toBeUndefined();
    expect(ch.browser_specific_settings).toBeUndefined();
    expect(ch.background).toEqual({ service_worker: 'background.js' });
    expect(Array.isArray(ch.web_accessible_resources)).toBe(true);
    expect(typeof ch.web_accessible_resources?.[0]).toBe('object');
  });

  it('مُفسَد مقيس: إبقاء service_worker في هدف firefox يُسقط التحقّق', () => {
    const fnSrc = extractFn(PACK_JS, 'function manifestForTarget(').replace(
      'if (manifest.background && manifest.background.service_worker)',
      'if (false && manifest.background && manifest.background.service_worker)',
    );
    const broken = new Function(`${fnSrc} return manifestForTarget;`)() as (
      raw: ManifestShape,
      target: string,
    ) => ManifestShape;
    const ff = broken(SOURCE_MANIFEST, 'firefox');
    expect(() => assertFirefoxContract(ff)).toThrow();
  });
});

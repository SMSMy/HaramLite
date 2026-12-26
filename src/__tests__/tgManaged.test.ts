import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import indexHtml from '../../index.html?raw';

const h = vi.hoisted(() => ({
  invoke: vi.fn<(cmd: string, args?: unknown) => Promise<unknown>>(async () => null),
  listeners: new Map<string, (ev: { payload: unknown }) => void>(),
}));
vi.mock('@tauri-apps/api/core', () => ({ invoke: h.invoke }));
vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn(async (event: string, cb: (ev: { payload: unknown }) => void) => {
    h.listeners.set(event, cb);
    return () => { h.listeners.delete(event); };
  }),
}));
vi.mock('@tauri-apps/plugin-opener', () => ({ openUrl: vi.fn(async () => {}) }));

vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'Date'] });

import { wireTelegram } from '../integration';
import { collectSettings, setHasTelegramSecrets, setTelegramManaged, setTelegramToken } from '../settings';
import { wireSettings } from '../settingsPanel';

function mountApp(): void {
  document.body.innerHTML = new DOMParser().parseFromString(indexHtml as string, 'text/html').body.innerHTML;
}

describe('Telegram Managed Bots UI & settings isolation', () => {
  beforeEach(() => {
    localStorage.clear();
    h.invoke.mockReset();
    h.listeners.clear();
    setTelegramManaged(false, '');
    setTelegramToken(null, false);
    setHasTelegramSecrets(false, false);
  });

  afterEach(() => {
    vi.clearAllTimers();
    document.body.innerHTML = '';
  });

  it('includes telegram_managed & telegram_managed_bot_id in collectSettings and omits unedited secrets as null', () => {
    setTelegramManaged(true, '88001');
    setTelegramToken('555:SEEDED_MANAGED', false);
    localStorage.setItem('hl.tg_rotate_token', 'should_never_be_read');
    const s = collectSettings();
    expect(s.telegram_managed).toBe(true);
    expect(s.telegram_managed_bot_id).toBe('88001');
    expect(s.telegram_token).toBeNull();
    expect(s.telegram_rotate_token).toBeNull();
  });

  it('syncs rotated managed token on settings-changed without leaking plaintext into DOM or marking token dirty', async () => {
    mountApp();
    h.invoke.mockImplementation(async (cmd) => {
      if (cmd === 'get_settings') {
        return {
          telegram_token: '',
          telegram_api_hash: '',
          has_telegram_token: true,
          has_telegram_api_hash: false,
          telegram_managed: true,
          telegram_managed_bot_id: '88001',
        };
      }
      if (cmd === 'telegram_status') {
        return { running: true, last_error: '', queue: 0, paired_id: 7001 };
      }
      return null;
    });

    wireSettings();
    wireTelegram();
    await Promise.resolve();
    await Promise.resolve();

    const onChanged = h.listeners.get('settings-changed');
    expect(onChanged).toBeDefined();
    onChanged!({
      payload: {
        telegram_enabled: true,
        telegram_user_id: '7001',
        telegram_token: '',
        has_telegram_token: true,
        telegram_managed: true,
        telegram_managed_bot_id: '88001',
      },
    });

    const tokInput = document.getElementById('tg-token') as HTMLInputElement;
    expect(tokInput.value).toBe('');
    expect(tokInput.placeholder).not.toBe('123456:ABC-DEF…');
    expect(document.getElementById('tg-managed-rotate')!.classList.contains('hidden')).toBe(false);
    // Unrelated collectSettings must still send telegram_token: null so Rust cannot revert rotation
    const collected = collectSettings();
    expect(collected.telegram_token).toBeNull();
    expect(collected.telegram_managed).toBe(true);
  });

  it('clears managed flags and hides rotate button when user types a manual token', async () => {
    mountApp();
    h.invoke.mockImplementation(async (cmd) => {
      if (cmd === 'get_settings') {
        return {
          telegram_token: '',
          telegram_api_hash: '',
          has_telegram_token: true,
          has_telegram_api_hash: false,
          telegram_managed: true,
          telegram_managed_bot_id: '88001',
        };
      }
      if (cmd === 'telegram_status') {
        return { running: true, last_error: '', queue: 0, paired_id: 7001, identity: { applied: true, name: 'HaramLite' } };
      }
      return null;
    });

    wireTelegram();
    await Promise.resolve();
    await Promise.resolve();

    const rotateBtn = document.getElementById('tg-managed-rotate')!;
    expect(rotateBtn.classList.contains('hidden')).toBe(false);

    const tokenInput = document.getElementById('tg-token') as HTMLInputElement;
    expect(tokenInput.value).toBe('');
    tokenInput.value = '123:MANUAL_BOTFATHER';
    tokenInput.dispatchEvent(new Event('input', { bubbles: true }));

    expect(rotateBtn.classList.contains('hidden')).toBe(true);
    const collected = collectSettings();
    expect(collected.telegram_managed).toBe(false);
    expect(collected.telegram_managed_bot_id).toBe('');
    expect(collected.telegram_token).toBe('123:MANUAL_BOTFATHER');
  });

  it('keeps pairing secret in Rust IPC, retries transient poll errors, and transitions cleanly on delivery', async () => {
    mountApp();
    let pollCount = 0;
    const pollArgs: unknown[] = [];
    h.invoke.mockImplementation(async (cmd, args) => {
      if (cmd === 'get_settings') {
        return pollCount >= 3
          ? {
              telegram_token: '555:PAIRED_MANAGED',
              telegram_user_id: '7001',
              telegram_managed: true,
              telegram_managed_bot_id: '88005',
              telegram_api_hash: '',
            }
          : { telegram_token: '', telegram_api_hash: '', telegram_managed: false, telegram_managed_bot_id: '' };
      }
      if (cmd === 'telegram_status') {
        return { running: pollCount >= 3, last_error: '', queue: 0, paired_id: pollCount >= 3 ? 7001 : null };
      }
      if (cmd === 'telegram_managed_pair_start') {
        return {
          qr_url: 'https://t.me/HaramLite_bot?start=pair_0123456789abcdef0123456789abcdef',
          qr_svg: '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><path d="M1,1h1v1h-1z"/></svg>',
          expires_in: 300,
        };
      }
      if (cmd === 'telegram_managed_pair_poll') {
        pollArgs.push(args);
        pollCount += 1;
        if (pollCount === 1) return { status: 'pending' };
        if (pollCount === 2) throw new Error('temporary network blip');
        return { status: 'delivered', bot_user_id: 88005, owner_user_id: 7001 };
      }
      return null;
    });

    wireTelegram();
    await Promise.resolve();

    const pairBtn = document.getElementById('tg-managed-pair') as HTMLButtonElement;
    pairBtn.click();
    await Promise.resolve();
    await Promise.resolve();

    const qrBox = document.getElementById('tg-managed-qr-box')!;
    const svgWrap = document.getElementById('tg-managed-qr-svg')!;
    expect(qrBox.classList.contains('hidden')).toBe(false);
    expect(svgWrap.querySelector('svg')).not.toBeNull();
    expect(pairBtn.disabled).toBe(true);

    // First poll -> pending
    await vi.advanceTimersByTimeAsync(2000);
    await Promise.resolve();
    expect(qrBox.classList.contains('hidden')).toBe(false);
    expect(pollArgs[0]).toBeUndefined();

    // Second poll -> transient error (should retry, not abort)
    await vi.advanceTimersByTimeAsync(2000);
    await Promise.resolve();
    expect(qrBox.classList.contains('hidden')).toBe(false);
    expect(pairBtn.disabled).toBe(true);

    // Third poll -> delivered
    await vi.advanceTimersByTimeAsync(2000);
    await Promise.resolve();
    await Promise.resolve();

    expect(qrBox.classList.contains('hidden')).toBe(true);
    expect(pairBtn.disabled).toBe(false);
    expect((document.getElementById('tg-owner') as HTMLInputElement).value).toBe('7001');
    expect((document.getElementById('setting-telegram') as HTMLInputElement).checked).toBe(true);
    expect(document.getElementById('tg-managed-rotate')!.classList.contains('hidden')).toBe(false);
    expect(collectSettings().telegram_managed).toBe(true);
    expect(collectSettings().telegram_managed_bot_id).toBe('88005');
    expect(collectSettings().telegram_token).toBeNull();
  });

  it('re-enables pair button on unknown poll status or cancellation', async () => {
    mountApp();
    let pollCalls = 0;
    const cancelCalls: string[] = [];
    h.invoke.mockImplementation(async (cmd) => {
      if (cmd === 'get_settings') {
        return { telegram_token: '', telegram_api_hash: '', telegram_managed: false, telegram_managed_bot_id: '' };
      }
      if (cmd === 'telegram_status') {
        return { running: false, last_error: '', queue: 0, paired_id: null };
      }
      if (cmd === 'telegram_managed_pair_start') {
        return {
          qr_url: 'https://t.me/HaramLite_bot?start=pair_0123456789abcdef0123456789abcdef',
          qr_svg: '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><path d="M1,1h1v1h-1z"/></svg>',
          expires_in: 300,
        };
      }
      if (cmd === 'telegram_managed_pair_poll') {
        pollCalls += 1;
        return { status: 'unexpected_status' };
      }
      if (cmd === 'telegram_managed_pair_cancel') {
        cancelCalls.push(cmd);
      }
      return null;
    });

    wireTelegram();
    await Promise.resolve();

    const pairBtn = document.getElementById('tg-managed-pair') as HTMLButtonElement;
    pairBtn.click();
    await Promise.resolve();
    await Promise.resolve();

    await vi.advanceTimersByTimeAsync(2000);
    await Promise.resolve();
    expect(pollCalls).toBe(1);
    expect(pairBtn.disabled).toBe(false);
    expect(cancelCalls.length).toBe(1);

    document.getElementById('tg-managed-qr-cancel')!.click();
    expect(cancelCalls.length).toBe(2);
  });

  it('cancels backend session again if panel closes while pair_start is in flight', async () => {
    mountApp();
    let resolveStart!: (v: unknown) => void;
    let pollCalls = 0;
    const cancelCalls: string[] = [];
    h.invoke.mockImplementation((cmd) => {
      if (cmd === 'get_settings') {
        return Promise.resolve({ telegram_token: '', telegram_api_hash: '', telegram_managed: false, telegram_managed_bot_id: '' });
      }
      if (cmd === 'telegram_status') {
        return Promise.resolve({ running: false, last_error: '', queue: 0, paired_id: null });
      }
      if (cmd === 'telegram_managed_pair_start') {
        return new Promise((res) => { resolveStart = res; });
      }
      if (cmd === 'telegram_managed_pair_poll') {
        pollCalls += 1;
        return Promise.resolve({ status: 'pending' });
      }
      if (cmd === 'telegram_managed_pair_cancel') {
        cancelCalls.push(cmd);
      }
      return Promise.resolve(null);
    });

    wireTelegram();
    await Promise.resolve();

    (document.getElementById('btn-telegram') as HTMLButtonElement).click();
    (document.getElementById('tg-managed-pair') as HTMLButtonElement).click();
    await Promise.resolve();
    expect(cancelCalls.length).toBe(0);

    // User closes the panel while telegram_managed_pair_start is still awaiting the broker
    (document.getElementById('tg-close') as HTMLButtonElement).click();
    expect(cancelCalls.length).toBe(1);

    // Stale pair_start resolves later -> must cancel again in Rust, stay hidden, and never poll
    resolveStart({
      qr_url: 'https://t.me/HaramLite_bot?start=pair_late',
      qr_svg: '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"></svg>',
      expires_in: 300,
    });
    await Promise.resolve();
    await Promise.resolve();
    await vi.advanceTimersByTimeAsync(10000);

    expect(cancelCalls.length).toBe(2);
    expect(document.getElementById('tg-managed-qr-box')!.classList.contains('hidden')).toBe(true);
    expect(pollCalls).toBe(0);
  });
});

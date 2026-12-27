import { runCleanup } from './db';
import {
  type Env,
  type RateLimitBinding,
  type WorkerDeps,
  jsonResponse,
  logServerError,
  normalizeIpRateLimitKey,
} from './http';
import { handlePairAck, handlePairPoll, handlePairStart } from './routes/pair';
import { handleTokenAck, handleTokenReplace } from './routes/token';
import { handleWebhook } from './routes/webhook';
import type { TelegramCallOptions } from './telegram';

export type { Env, RateLimitBinding, WorkerDeps };
export { normalizeIpRateLimitKey, runCleanup };

export function createWorkerHandler(deps: WorkerDeps = {}) {
  const nowSec = deps.nowSec ?? (() => Math.floor(Date.now() / 1000));
  const fetchFn = deps.fetchFn ?? fetch;
  const telegramOpts: TelegramCallOptions | undefined =
    deps.telegramTimeoutMs !== undefined
      ? { timeoutMs: deps.telegramTimeoutMs }
      : undefined;

  return {
    async fetch(req: Request, env: Env): Promise<Response> {
      let pathname = 'unknown';
      try {
        const url = new URL(req.url);
        pathname = url.pathname;
        const now = nowSec();

        if (pathname === '/tg/health') {
          if (req.method !== 'GET') {
            return jsonResponse({ error: 'method_not_allowed' }, 405);
          }
          return jsonResponse({ ok: true });
        }

        if (req.method !== 'POST') {
          return jsonResponse({ error: 'method_not_allowed' }, 405);
        }

        switch (pathname) {
          case '/tg/pair/start':
            return await handlePairStart(req, env, now);
          case '/tg/webhook':
            return await handleWebhook(req, env, nowSec, fetchFn, telegramOpts);
          case '/tg/pair/poll':
            return await handlePairPoll(req, env, now);
          case '/tg/pair/ack':
            return await handlePairAck(req, env);
          case '/tg/token/replace':
            return await handleTokenReplace(req, env, nowSec, fetchFn, telegramOpts);
          case '/tg/token/ack':
            return await handleTokenAck(req, env);
          default:
            return jsonResponse({ error: 'not_found' }, 404);
        }
      } catch (err) {
        logServerError('unhandled_fetch_error', {
          method: req.method,
          path: pathname,
          error_name: err instanceof Error ? err.name : 'UnknownError',
        });
        return jsonResponse({ error: 'internal_error' }, 500);
      }
    },

    async scheduled(
      _controller: ScheduledController,
      env: Env,
      ctx: ExecutionContext,
    ): Promise<void> {
      ctx.waitUntil(
        runCleanup(env, nowSec()).catch((err) => {
          logServerError('scheduled_cleanup_failed', {
            error_name: err instanceof Error ? err.name : 'UnknownError',
          });
          throw err;
        }),
      );
    },
  };
}

export default createWorkerHandler();

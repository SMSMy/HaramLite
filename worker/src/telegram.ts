export type FetchFn = (input: RequestInfo | URL, init?: RequestInit) => Promise<Response>;

const TG_API_BASE = 'https://api.telegram.org';

/** Sanitized error raised when a Telegram Bot API call fails (never holds bot tokens). */
export class TelegramApiError extends Error {
  readonly status: number;
  readonly method: string;

  constructor(method: string, status: number, message: string) {
    super(`Telegram ${method} failed (${status}): ${message}`);
    this.name = 'TelegramApiError';
    this.status = status;
    this.method = method;
  }
}

interface TelegramApiResponse<T> {
  ok?: boolean;
  result?: T;
  error_code?: number;
  description?: string;
}

async function callTelegram<T>(
  botToken: string,
  method: string,
  payload: Record<string, unknown>,
  fetchFn: FetchFn = fetch,
): Promise<T> {
  const res = await fetchFn(`${TG_API_BASE}/bot${botToken}/${method}`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(payload),
  });

  let data: TelegramApiResponse<T> | null = null;
  try {
    data = (await res.json()) as TelegramApiResponse<T>;
  } catch {
    throw new TelegramApiError(method, res.status, 'Invalid JSON response');
  }

  if (!res.ok || !data?.ok || data.result === undefined) {
    const code = data?.error_code ?? res.status;
    const desc = data?.description ?? `HTTP ${res.status}`;
    throw new TelegramApiError(method, code, desc);
  }

  return data.result;
}

/**
 * Prompts the user in private chat with a `KeyboardButtonRequestManagedBot`
 * reply keyboard (`resize_keyboard` + `one_time_keyboard`).
 */
export async function sendManagedBotRequest(
  botToken: string,
  chatId: number,
  requestId: number,
  fetchFn: FetchFn = fetch,
): Promise<void> {
  await callTelegram<unknown>(
    botToken,
    'sendMessage',
    {
      chat_id: chatId,
      text: 'اضغط الزر بالأسفل لإنشاء بوت جديد وربطه تلقائياً بتطبيق HaramLite:',
      reply_markup: {
        keyboard: [
          [
            {
              text: '🤖 إنشاء وربط بوت HaramLite',
              request_managed_bot: {
                request_id: requestId,
                suggested_name: 'HaramLite',
              },
            },
          ],
        ],
        resize_keyboard: true,
        one_time_keyboard: true,
      },
    },
    fetchFn,
  );
}

/** Sends a short status message in private chat, optionally clearing the custom keyboard. */
export async function sendPlainMessage(
  botToken: string,
  chatId: number,
  text: string,
  removeKeyboard = false,
  fetchFn: FetchFn = fetch,
): Promise<void> {
  const payload: Record<string, unknown> = {
    chat_id: chatId,
    text,
  };
  if (removeKeyboard) {
    payload.reply_markup = { remove_keyboard: true };
  }
  await callTelegram<unknown>(botToken, 'sendMessage', payload, fetchFn);
}

/**
 * Fetches the token of a managed bot using the official Bot API parameter `user_id`.
 */
export async function getManagedBotToken(
  botToken: string,
  botUserId: number,
  fetchFn: FetchFn = fetch,
): Promise<string> {
  const token = await callTelegram<string>(
    botToken,
    'getManagedBotToken',
    { user_id: botUserId },
    fetchFn,
  );
  if (typeof token !== 'string' || !token) {
    throw new TelegramApiError('getManagedBotToken', 502, 'Empty token returned');
  }
  return token;
}

/**
 * Revokes and replaces the token of a managed bot (`user_id` parameter).
 * Telegram returns the new token string directly and invalidates the old one immediately.
 */
export async function replaceManagedBotToken(
  botToken: string,
  botUserId: number,
  fetchFn: FetchFn = fetch,
): Promise<string> {
  const token = await callTelegram<string>(
    botToken,
    'replaceManagedBotToken',
    { user_id: botUserId },
    fetchFn,
  );
  if (typeof token !== 'string' || !token) {
    throw new TelegramApiError('replaceManagedBotToken', 502, 'Empty token returned');
  }
  return token;
}

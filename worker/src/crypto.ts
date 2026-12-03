const encoder = new TextEncoder();
const decoder = new TextDecoder();

function toHex(bytes: Uint8Array): string {
  let out = '';
  for (let i = 0; i < bytes.length; i++) {
    out += bytes[i].toString(16).padStart(2, '0');
  }
  return out;
}

function bytesToBase64Url(bytes: Uint8Array): string {
  let bin = '';
  for (let i = 0; i < bytes.length; i++) {
    bin += String.fromCharCode(bytes[i]);
  }
  return btoa(bin).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/g, '');
}

function base64ToBytes(input: string): Uint8Array {
  const normalized = input.trim().replace(/-/g, '+').replace(/_/g, '/');
  const pad = normalized.length % 4 === 0 ? '' : '='.repeat(4 - (normalized.length % 4));
  const bin = atob(normalized + pad);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) {
    out[i] = bin.charCodeAt(i);
  }
  return out;
}

type AesKeyUsage = 'encrypt' | 'decrypt';

async function importAesKey(keyBase64: string, usages: AesKeyUsage[]): Promise<CryptoKey> {
  const raw = base64ToBytes(keyBase64);
  if (raw.byteLength !== 32) {
    throw new Error('PAYLOAD_ENC_KEY must decode to 32 bytes (256 bits)');
  }
  return crypto.subtle.importKey('raw', raw, { name: 'AES-GCM' }, false, usages);
}

/** Computes lowercase hex SHA-256 digest of a UTF-8 string. */
export async function sha256Hex(input: string): Promise<string> {
  const digest = await crypto.subtle.digest('SHA-256', encoder.encode(input));
  return toHex(new Uint8Array(digest));
}

/**
 * Constant-time string equality check via SHA-256 normalization.
 * Hashing both sides produces fixed 32-byte buffers so length differences
 * cannot short-circuit timing.
 */
export async function constantTimeEqual(a: string, b: string): Promise<boolean> {
  const [da, db] = await Promise.all([
    crypto.subtle.digest('SHA-256', encoder.encode(a)),
    crypto.subtle.digest('SHA-256', encoder.encode(b)),
  ]);
  const ba = new Uint8Array(da);
  const bb = new Uint8Array(db);
  let diff = 0;
  for (let i = 0; i < 32; i++) {
    diff |= ba[i] ^ bb[i];
  }
  return diff === 0;
}

/** Generates `byteLen` CSPRNG bytes encoded as lowercase hex. */
export function randomHex(byteLen: number): string {
  const buf = new Uint8Array(byteLen);
  crypto.getRandomValues(buf);
  return toHex(buf);
}

/** Generates `byteLen` CSPRNG bytes encoded as unpadded base64url. */
export function randomBase64Url(byteLen: number): string {
  const buf = new Uint8Array(byteLen);
  crypto.getRandomValues(buf);
  return bytesToBase64Url(buf);
}

/**
 * Encrypts `plaintext` using AES-256-GCM with a fresh 96-bit random IV and
 * explicit Additional Authenticated Data (`aad`) bound to the owning D1 row.
 */
export async function encryptPayload(
  keyBase64: string,
  plaintext: string,
  aad: string,
): Promise<string> {
  const key = await importAesKey(keyBase64, ['encrypt']);
  const iv = new Uint8Array(12);
  crypto.getRandomValues(iv);
  const ciphertext = await crypto.subtle.encrypt(
    {
      name: 'AES-GCM',
      iv,
      additionalData: encoder.encode(aad),
    },
    key,
    encoder.encode(plaintext),
  );
  return `v1:${bytesToBase64Url(iv)}:${bytesToBase64Url(new Uint8Array(ciphertext))}`;
}

/**
 * Decrypts a `v1:<iv>:<ct>` payload using AES-256-GCM and verifies `aad`.
 * Throws if tampered, corrupted, or paired with a different row's AAD.
 */
export async function decryptPayload(
  keyBase64: string,
  sealed: string,
  aad: string,
): Promise<string> {
  const parts = sealed.split(':');
  if (parts.length !== 3 || parts[0] !== 'v1' || !parts[1] || !parts[2]) {
    throw new Error('Invalid sealed payload format');
  }
  const iv = base64ToBytes(parts[1]);
  if (iv.byteLength !== 12) {
    throw new Error('Invalid AES-GCM IV length');
  }
  const ciphertext = base64ToBytes(parts[2]);
  const key = await importAesKey(keyBase64, ['decrypt']);
  const plaintext = await crypto.subtle.decrypt(
    {
      name: 'AES-GCM',
      iv,
      additionalData: encoder.encode(aad),
    },
    key,
    ciphertext,
  );
  return decoder.decode(plaintext);
}

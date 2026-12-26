import { readdirSync, readFileSync } from 'node:fs';
import { DatabaseSync } from 'node:sqlite';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = dirname(fileURLToPath(import.meta.url));
const MIGRATIONS_DIR = resolve(__dirname, '../migrations');

function loadMigrations(): Array<{ name: string; sql: string }> {
  const files = readdirSync(MIGRATIONS_DIR)
    .filter((f) => f.endsWith('.sql'))
    .sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
  if (files.length === 0) {
    throw new Error(`No .sql migration files found in ${MIGRATIONS_DIR}`);
  }
  return files.map((name) => ({
    name,
    sql: readFileSync(resolve(MIGRATIONS_DIR, name), 'utf8'),
  }));
}

const MIGRATIONS = loadMigrations();

export type BeforeQueryHook = (
  sql: string,
  op: 'first' | 'run' | 'all',
) => Promise<void> | void;

class SqlitePreparedStatement {
  private readonly db: SqliteD1Database;
  private readonly sql: string;
  private readonly params: unknown[];

  constructor(db: SqliteD1Database, sql: string, params: unknown[] = []) {
    this.db = db;
    this.sql = sql;
    this.params = params;
  }

  bind(...values: unknown[]): D1PreparedStatement {
    return new SqlitePreparedStatement(
      this.db,
      this.sql,
      values,
    ) as unknown as D1PreparedStatement;
  }

  async first<T = unknown>(colName?: string): Promise<T | null> {
    if (this.db.beforeQuery && !this.db.inBatch) {
      await this.db.beforeQuery(this.sql, 'first');
    }
    this.db.recordOp(this.sql);
    const stmt = this.db.raw.prepare(this.sql);
    const row = stmt.get(...this.params);
    if (!row) return null;
    if (colName) {
      return (row[colName] as T) ?? null;
    }
    return row as T;
  }

  async run<T = unknown>(): Promise<D1Result<T>> {
    if (this.db.beforeQuery && !this.db.inBatch) {
      await this.db.beforeQuery(this.sql, 'run');
    }
    this.db.recordOp(this.sql);
    const stmt = this.db.raw.prepare(this.sql);
    const info = stmt.run(...this.params);
    return {
      results: [] as T[],
      success: true,
      meta: {
        duration: 0,
        size_after: 0,
        rows_read: 0,
        rows_written: Number(info.changes),
        last_row_id: Number(info.lastInsertRowid),
        changed_db: Number(info.changes) > 0,
        changes: Number(info.changes),
      },
    };
  }

  async all<T = unknown>(): Promise<D1Result<T>> {
    if (this.db.beforeQuery && !this.db.inBatch) {
      await this.db.beforeQuery(this.sql, 'all');
    }
    this.db.recordOp(this.sql);
    const stmt = this.db.raw.prepare(this.sql);
    const rows = stmt.all(...this.params) as T[];
    return {
      results: rows,
      success: true,
      meta: {
        duration: 0,
        size_after: 0,
        rows_read: rows.length,
        rows_written: 0,
        last_row_id: 0,
        changed_db: false,
        changes: 0,
      },
    };
  }

  async raw<T = unknown[]>(): Promise<T[]> {
    const res = await this.all<Record<string, unknown>>();
    return res.results.map((r) => Object.values(r)) as unknown as T[];
  }
}

export class SqliteD1Database {
  readonly raw: DatabaseSync;
  readonly appliedMigrations: readonly string[];
  reads = 0;
  writes = 0;
  inBatch = false;
  beforeQuery?: BeforeQueryHook;

  constructor() {
    this.raw = new DatabaseSync(':memory:');
    for (const migration of MIGRATIONS) {
      this.raw.exec(migration.sql);
    }
    this.appliedMigrations = MIGRATIONS.map((m) => m.name);
  }

  resetCounters(): void {
    this.reads = 0;
    this.writes = 0;
  }

  recordOp(sql: string): void {
    const lead = sql.trimStart().slice(0, 6).toUpperCase();
    if (lead === 'SELECT') {
      this.reads += 1;
    } else {
      this.writes += 1;
    }
  }

  prepare(query: string): D1PreparedStatement {
    return new SqlitePreparedStatement(this, query) as unknown as D1PreparedStatement;
  }

  async batch<T = unknown>(statements: D1PreparedStatement[]): Promise<D1Result<T>[]> {
    this.raw.exec('BEGIN IMMEDIATE');
    this.inBatch = true;
    try {
      const results: D1Result<T>[] = [];
      for (const stmt of statements) {
        results.push(await stmt.run<T>());
      }
      this.raw.exec('COMMIT');
      return results;
    } catch (err) {
      this.raw.exec('ROLLBACK');
      throw err;
    } finally {
      this.inBatch = false;
    }
  }

  async exec(query: string): Promise<D1ExecResult> {
    this.raw.exec(query);
    return { count: 1, duration: 0 };
  }

  async dump(): Promise<ArrayBuffer> {
    return new ArrayBuffer(0);
  }
}

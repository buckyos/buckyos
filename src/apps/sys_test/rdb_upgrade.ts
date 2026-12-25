import type {
  RdbCopyDatabase,
  RdbDatabase,
  RdbTransaction,
  RdbUpgradeContext,
} from "@sys-test/websdk-node-types";

type NodeSdkModule = typeof import("@sys-test/websdk-node-types");
type Photo = ReturnType<typeof fixture>;
const batchSize = 500;

function fixture(id: number, count: number) {
  return {
    id,
    title: `Photo ${id}`,
    album: Math.floor((id - 1) / 100),
    revision: 3 + Math.floor((id - 1) / 100),
    position: (id - 1) % 100,
    reference: id % 17 === 0 ? count + 20 : id % 23 === 0 ? 1 : null,
    uri: `photos/${id}.jpg`,
    deleted: 0,
    orientation: 1,
    sort_key: id * 2,
  };
}

function values(rows: Photo[]) {
  return {
    sql: `WITH batch(p) AS (VALUES ${
      rows.map((_, i) => `($${i + 1})`).join(",")
    })`,
    params: rows.map((row) => JSON.stringify(row)),
  };
}

const fields = "id,title,album,revision,position,reference";
const extract = fields.split(",").map((key) => `p->>'${key}'`).join(",");

async function seed(db: RdbDatabase, count: number) {
  for (let cursor = 0; cursor < count; cursor += batchSize) {
    const { sql, params } = values(Array.from(
      { length: Math.min(count - cursor, batchSize) },
      (_, i) => fixture(cursor + i + 1, count),
    ));
    await db.execute(
      `${sql} INSERT INTO photos(${fields},uri)
       SELECT ${extract},p->>'uri' FROM batch WHERE 1 ON CONFLICT(id) DO NOTHING`,
      params,
    );
  }
}

async function page(db: RdbDatabase, cursor: number, limit: number) {
  const sql = db.version === 1
    ? `SELECT ${fields},uri,0 AS deleted,1 AS orientation,id*2 AS sort_key FROM photos`
    : `SELECT a.id,title,album,revision,position,reference,uri,deleted,orientation,
         ${db.version === 2 ? "a.id*2" : "sort_key"} AS sort_key
       FROM assets a LEFT JOIN sources USING(id)`;
  const rows = await db.query(`${sql} WHERE id>$1 ORDER BY id LIMIT $2`, [
    cursor,
    limit,
  ]);
  return rows.map((row) => ({
    id: Number(row.id),
    title: String(row.title),
    album: Number(row.album),
    revision: Number(row.revision),
    position: Number(row.position),
    reference: row.reference === null ? null : Number(row.reference),
    uri: String(row.uri),
    deleted: Number(row.deleted),
    orientation: Number(row.orientation),
    sort_key: Number(row.sort_key),
  }));
}

export async function findPhoto(newestFirst: RdbDatabase[], id: number) {
  for (const db of newestFirst) {
    const [photo] = await page(db, id - 1, 1);
    if (photo?.id === id) return photo.deleted ? null : photo;
  }
  return null;
}

async function mergedPage(newestFirst: RdbDatabase[], cursor: number) {
  const photos = new Map<number, Photo>();
  for (const db of newestFirst) {
    for (const photo of await page(db, cursor, batchSize)) {
      if (!photos.has(photo.id)) photos.set(photo.id, photo);
    }
  }
  const keys = [...photos.keys()].sort((a, b) => a - b).slice(0, batchSize);
  return {
    next: keys.at(-1),
    rows: keys.map((id) => photos.get(id)!).filter((p) => !p.deleted),
  };
}

async function verify(stores: RdbDatabase[], count: number, edited: boolean) {
  let expected = 1;
  let cursor = 0;
  while (true) {
    const { next, rows } = await mergedPage(stores, cursor);
    if (next === undefined) break;
    if (next <= cursor) throw Error("pagination stalled");
    cursor = next;
    for (const photo of rows) {
      if (edited && expected === count - 1) expected++;
      const wanted = fixture(expected, count);
      if (edited && expected === count) wanted.title = "Renamed";
      if (JSON.stringify(photo) !== JSON.stringify(wanted)) {
        throw Error(`asset mismatch at ${expected}`);
      }
      expected++;
    }
  }
  if (expected !== count + (edited ? 2 : 1)) throw Error("missing assets");
  if (edited && await findPhoto(stores, count - 1)) {
    throw Error("deleted asset resurfaced");
  }
}

async function writeBatch(
  tx: RdbTransaction,
  version: number,
  rows: Photo[],
  edit = false,
) {
  const { sql, params } = values(rows);
  const v3 = version === 3;
  const conflict = edit
    ? "DO UPDATE SET title=excluded.title, deleted=excluded.deleted"
    : "DO NOTHING";
  await tx.execute(
    `${sql} INSERT INTO assets(${fields},deleted,orientation${
      v3 ? ",sort_key" : ""
    })
     SELECT ${extract},p->>'deleted',p->>'orientation'${
      v3 ? ",p->>'sort_key'" : ""
    }
     FROM batch WHERE 1 ON CONFLICT(id) ${conflict}`,
    params,
  );
  await tx.execute(
    `${sql} INSERT INTO sources(id,uri)
     SELECT id,p->>'uri' FROM batch JOIN assets ON id=p->>'id'
     WHERE deleted=0 ON CONFLICT(id) DO NOTHING`,
    params,
  );
  if (edit) {
    await tx.execute(
      "DELETE FROM sources WHERE id IN (SELECT id FROM assets WHERE deleted=1)",
    );
  }
}

async function backfill(
  ctx: RdbUpgradeContext,
  target: RdbDatabase,
  source: RdbCopyDatabase,
  end: number,
  total: number,
) {
  const [checkpoint] = await target.query(
    "SELECT cursor FROM checkpoints WHERE copy_id=$1",
    [source.copyId],
  );
  let cursor = Number(checkpoint?.cursor ?? 0);
  while (cursor < end) {
    const rows = await page(source, cursor, Math.min(batchSize, end - cursor));
    if (!rows.length) break;
    const next = rows[rows.length - 1].id;
    await target.transaction(async (tx) => {
      await writeBatch(tx, target.version, rows);
      await tx.execute(
        "INSERT INTO checkpoints(copy_id,cursor) VALUES ($1,$2) " +
          "ON CONFLICT(copy_id) DO UPDATE SET cursor=max(cursor,excluded.cursor)",
        [source.copyId, next],
      );
    });
    cursor = next;
    if (cursor % 5000 === 0 || cursor >= total || cursor === end) {
      await ctx.reportProgress({
        copyId: source.copyId,
        cursor,
        done: Math.min(total, cursor),
        total,
      });
    }
  }
}

async function withLibrary(
  ctx: RdbUpgradeContext,
  run: (target: RdbCopyDatabase, sources: RdbCopyDatabase[]) => Promise<void>,
) {
  const target = await ctx.openTarget("library");
  let sources: RdbCopyDatabase[] = [];
  try {
    sources = await ctx.openSources("library");
    sources.sort((a, b) => b.version - a.version);
    await run(target, sources);
  } finally {
    await Promise.all([target, ...sources].map((db) => db.close()));
  }
}

async function finish(ctx: RdbUpgradeContext, count: number, edited: boolean) {
  await withLibrary(ctx, async (target, sources) => {
    for (const source of sources) {
      await backfill(ctx, target, source, Infinity, count);
    }
    await verify([target], count, edited);
  });
  for (const source of ctx.status.sources) {
    await ctx.releaseSources([source.copyId]);
  }
}

export async function offlineUpgrade(sdk: NodeSdkModule, count: number) {
  return await sdk.prepareRdbUpgrade(async (ctx) => {
    if (ctx.status.phase === "preparing") {
      try {
        const business = await sdk.openRdb("library");
        await business.close();
        throw Error("business opened before ready");
      } catch (err) {
        if (!(err instanceof sdk.RdbError)) throw err;
      }
      await finish(ctx, count, false);
    }
  });
}

export async function progressiveUpgrade(
  sdk: NodeSdkModule,
  count: number,
  half: boolean,
  serve: () => void,
) {
  const ctx = await sdk.prepareRdbUpgrade(async (ctx) => {
    await withLibrary(ctx, async (target, sources) => {
      if (
        sources.length && (await findPhoto([target, ...sources], 1))?.id !== 1
      ) {
        throw Error("no readable library");
      }
    });
  });
  const ready = performance.now();
  serve();
  await withLibrary(ctx, async (target, sources) => {
    const stores = [target, ...sources];
    if (target.version === 2 && sources.length) {
      const edit = await findPhoto(stores, count);
      if (!edit) throw Error("missing edit target");
      const business = await sdk.openRdb("library");
      try {
        await Promise.all([
          backfill(ctx, target, sources[0], count / 2, count),
          business.transaction((tx) =>
            writeBatch(tx, 2, [
              { ...edit, title: "Renamed" },
              { ...fixture(count - 1, count), deleted: 1 },
              fixture(count + 1, count),
            ], true)
          ),
        ]);
      } finally {
        await business.close();
      }
    }
    await verify(stores, count, true);
  });
  if (!half) await finish(ctx, count, true);
  return { ctx, ready };
}

export async function runRdbUpgradeSelftest(
  sdk: NodeSdkModule,
  count: number,
  half = false,
  serve = () => {},
) {
  const start = performance.now();
  const initial = await sdk.rdbUpgradeStatus();
  if (!initial) throw Error("missing upgrade declaration");
  const { mode, targets } = initial;
  const version = targets[0].version;
  let ready: number;
  if (version === 1) {
    await sdk.prepareRdbUpgrade(async (ctx) => {
      await withLibrary(ctx, async (db) => {
        if (!db.readOnly) await seed(db, count);
        await verify([db], count, false);
      });
    });
    ready = performance.now();
    serve();
  } else if (mode === "offline") {
    await offlineUpgrade(sdk, count);
    ready = performance.now();
    serve();
  } else {
    ready = (await progressiveUpgrade(sdk, count, half, serve)).ready;
  }
  const status = await sdk.rdbUpgradeStatus();
  if (status?.phase !== "serving" || !!status.sources.length !== half) {
    throw Error("unexpected dependency state");
  }
  return {
    version,
    count,
    half,
    mode,
    elapsedMs: Math.round(performance.now() - start),
    offlineMs: Math.round(ready - start),
  };
}

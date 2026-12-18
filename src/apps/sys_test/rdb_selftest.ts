type NodeSdkModule = typeof import("@sys-test/websdk-node-types");

const insert =
  "INSERT INTO claims(game_id, revision, request_id) VALUES ($1,$2,$3) " +
  "ON CONFLICT (game_id, revision) DO NOTHING";
const read =
  "SELECT request_id, revision FROM claims WHERE revision=$2 AND game_id=$1";
const remove = "DELETE FROM claims WHERE game_id=$1 AND revision=$2";
const revision = 9223372036854775807n;

export async function runRdbSelftest({ buckyos, RdbError }: NodeSdkModule) {
  const gameId = crypto.randomUUID();

  async function claim() {
    const db = await buckyos.openRdb("games", { partition: "user_data" });
    try {
      const id = crypto.randomUUID();
      return await db.transaction(async (tx) => {
        const { rowsAffected } = await tx.execute(insert, [
          gameId,
          revision,
          id,
        ]);
        const [row] = await tx.query(read, [gameId, revision]);
        if (
          row?.revision !== revision ||
          (rowsAffected === 1 && row.request_id !== id)
        ) {
          throw new Error();
        }
        return { acquired: rowsAffected, requestId: row.request_id };
      });
    } finally {
      await db.close();
    }
  }

  try {
    try {
      const other = await buckyos.openRdb("undeclared");
      await other.close();
      throw new Error();
    } catch (err) {
      if (!(err instanceof RdbError && err.code === "instance_not_declared")) {
        throw err;
      }
    }

    const [a, b] = await Promise.all([claim(), claim()]);
    const acquired = a.acquired + b.acquired;
    if (acquired !== 1 || a.requestId !== b.requestId) throw new Error();

    const db = await buckyos.openRdb("games");
    try {
      const abort = new Error();
      try {
        await db.transaction(async (tx) => {
          const { rowsAffected } = await tx.execute(remove, [gameId, revision]);
          if (rowsAffected !== 1) throw new Error();
          throw abort;
        });
      } catch (err) {
        if (err !== abort) throw err;
      }

      const record = await db.transaction(async (tx) => {
        const [reopened] = await tx.query(read, [gameId, revision]);
        if (reopened?.request_id !== a.requestId) throw new Error();
        await tx.execute(remove, [gameId, revision]);
        const { rowsAffected } = await tx.execute(insert, [
          "systest",
          revision,
          a.requestId,
        ]);
        const [row] = await tx.query(read, ["systest", revision]);
        if (
          typeof row?.request_id !== "string" ||
          !/^[0-9a-f-]{36}$/.test(row.request_id)
        ) {
          throw new Error();
        }
        return { requestId: row.request_id, created: rowsAffected === 1 };
      });
      const { backend, version, partition } = db;
      return { ...record, acquired, backend, version, partition };
    } finally {
      await db.close();
    }
  } catch (error) {
    const code = typeof RdbError === "function" && error instanceof RdbError &&
        /^[a-z][a-z0-9_]{0,63}$/.test(error.code)
      ? error.code
      : "rdb_selftest_failed";
    throw new Error(code);
  }
}

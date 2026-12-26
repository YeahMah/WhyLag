// Runs the inbox on this PC only, for tests: node inbox/local.js [port]
// The database is in memory and behaves like the one at Cloudflare.

import { readFileSync } from "node:fs";
import { createServer } from "node:http";
import { DatabaseSync } from "node:sqlite";
import { pathToFileURL } from "node:url";
import worker from "./worker.js";

/** The part of Cloudflare's D1 that the inbox uses. */
export function database() {
    const db = new DatabaseSync(":memory:");
    db.exec(readFileSync(new URL("schema.sql", import.meta.url), "utf8"));
    const statement = (sql, values) => ({
        bind: (...v) => statement(sql, v),
        all: async () => ({ results: db.prepare(sql).all(...values) }),
        first: async (column) => db.prepare(sql).get(...values)?.[column] ?? null,
        run: async () => ({ meta: { changes: Number(db.prepare(sql).run(...values).changes) } }),
    });
    return { prepare: (sql) => statement(sql, []) };
}

export const TEST_KEY = "only-for-tests-on-this-pc-0000000000";

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
    const env = { DB: database(), KEY: TEST_KEY, OPEN: "yes" };
    const port = Number(process.argv[2] ?? 8787);
    createServer(async (from, to) => {
        const parts = [];
        for await (const part of from) parts.push(part);
        const body = parts.length ? Buffer.concat(parts) : undefined;
        const headers = { ...from.headers, "cf-connecting-ip": from.socket.remoteAddress };
        const answer = await worker.fetch(new Request(`http://127.0.0.1${from.url}`, { method: from.method, headers, body }), env);
        console.log(from.method, from.url, body?.length ?? 0, answer.status);
        to.writeHead(answer.status, Object.fromEntries(answer.headers));
        to.end(Buffer.from(await answer.arrayBuffer()));
    }).listen(port, "127.0.0.1", () => console.log(`http://127.0.0.1:${port}`));
}
